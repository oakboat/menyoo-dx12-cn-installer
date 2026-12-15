use crate::engine::{Reporter, app_data};
use anyhow::{Result, bail};
use reqwest::Client;
use std::{
    fs,
    time::{Duration, SystemTime},
};

const NODE_LIST_URLS: &[&str] = &[
    "https://raw.githubusercontent.com/hubporg/ghproxy-next/main/components/nodes.ts",
    "https://gh-proxy.com/https://raw.githubusercontent.com/hubporg/ghproxy-next/main/components/nodes.ts",
];
const CACHE_FILE: &str = "proxy-nodes.txt";
const CACHE_MAX_AGE: Duration = Duration::from_secs(24 * 60 * 60);
const FALLBACK_NODES: &[&str] = &["gh-proxy.com"];

pub fn node_url(node: &str, url: &str) -> String {
    format!("https://{node}/{url}")
}

pub fn parse_nodes(source: &str) -> Vec<String> {
    let mut nodes = Vec::new();
    for value in source.split("value:").skip(1) {
        let Some((_, rest)) = value.split_once('"') else {
            continue;
        };
        let Some((node, _)) = rest.split_once('"') else {
            continue;
        };
        let node = node.trim().to_ascii_lowercase();
        if valid_node(&node) && !nodes.iter().any(|known| known == &node) {
            nodes.push(node);
        }
    }
    nodes
}

fn valid_node(node: &str) -> bool {
    !node.is_empty()
        && node.len() <= 253
        && !node.starts_with('.')
        && !node.ends_with('.')
        && !node.contains(['/', '\\', ':', '?', '#', '@', ' '])
        && node
            .split('.')
            .all(|label| !label.is_empty() && !label.starts_with('-') && !label.ends_with('-'))
}

fn cached_nodes() -> Vec<String> {
    let Ok(path) = app_data().map(|data| data.join("cache").join(CACHE_FILE)) else {
        return Vec::new();
    };
    let Ok(metadata) = fs::metadata(&path) else {
        return Vec::new();
    };
    let Ok(modified) = metadata.modified() else {
        return Vec::new();
    };
    if SystemTime::now()
        .duration_since(modified)
        .unwrap_or(CACHE_MAX_AGE + Duration::from_secs(1))
        > CACHE_MAX_AGE
    {
        return Vec::new();
    }
    fs::read_to_string(path)
        .map(|text| {
            text.lines()
                .filter(|line| valid_node(line))
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

fn save_nodes(nodes: &[String]) -> Result<()> {
    let directory = app_data()?.join("cache");
    fs::create_dir_all(&directory)?;
    let mut file = tempfile::NamedTempFile::new_in(&directory)?;
    use std::io::Write;
    for node in nodes {
        writeln!(file, "{node}")?;
    }
    file.as_file().sync_all()?;
    file.persist(directory.join(CACHE_FILE))
        .map_err(|error| error.error)?;
    Ok(())
}

async fn download_nodes(report: &Reporter) -> Result<Vec<String>> {
    let client = Client::builder()
        .user_agent(concat!(
            "Menyoo-DX12-Chinese-Installer/",
            env!("CARGO_PKG_VERSION")
        ))
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(30))
        .build()?;
    for url in NODE_LIST_URLS {
        report.log(format!("获取 GitHub 加速节点列表：{url}"));
        let result = report
            .network(async {
                let response = client.get(*url).send().await?.error_for_status()?;
                Ok(response.text().await?)
            })
            .await;
        match result {
            Ok(text) => {
                let nodes = parse_nodes(&text);
                if !nodes.is_empty() {
                    save_nodes(&nodes)?;
                    return Ok(nodes);
                }
                report.log("节点列表格式无有效域名，将尝试备用地址");
            }
            Err(error) => report.log(format!("节点列表下载失败：{error:#}")),
        }
    }
    bail!("无法下载有效的 GitHub 加速节点列表")
}

pub async fn load_nodes(report: &Reporter) -> Vec<String> {
    let cached = cached_nodes();
    if !cached.is_empty() {
        report.log(format!(
            "使用缓存的 GitHub 加速节点列表，共 {} 个节点",
            cached.len()
        ));
        return cached;
    }
    if let Ok(nodes) = download_nodes(report).await {
        return nodes;
    }
    report.log("节点列表不可用，使用内置 gh-proxy.com 备用节点");
    FALLBACK_NODES
        .iter()
        .map(|node| (*node).to_owned())
        .collect()
}

pub fn ordered_urls(url: &str, mirror: bool, nodes: &[String]) -> Vec<String> {
    let mut urls = Vec::new();
    let add_node = |urls: &mut Vec<String>, node: &str| {
        let candidate = node_url(node, url);
        if !urls.iter().any(|known| known == &candidate) {
            urls.push(candidate);
        }
    };
    if mirror {
        for node in nodes {
            add_node(&mut urls, node);
        }
        urls.push(url.to_owned());
    } else {
        urls.push(url.to_owned());
        for node in nodes {
            add_node(&mut urls, node);
        }
    }
    urls
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_validates_public_node_list() {
        let nodes = parse_nodes(
            r#"{ value: "gh-proxy.com" }, { value: "GH-PROXY.COM" }, { value: "bad/node" }, { value: "gh.example.com" }"#,
        );
        assert_eq!(nodes, ["gh-proxy.com", "gh.example.com"]);
    }

    #[test]
    fn orders_mirror_nodes_before_official_source() {
        let nodes = vec!["a.example".into(), "b.example".into()];
        assert_eq!(
            ordered_urls("https://github.com/a.zip", true, &nodes),
            [
                "https://a.example/https://github.com/a.zip",
                "https://b.example/https://github.com/a.zip",
                "https://github.com/a.zip"
            ]
        );
        assert_eq!(
            ordered_urls("https://github.com/a.zip", false, &nodes)[0],
            "https://github.com/a.zip"
        );
    }
}
