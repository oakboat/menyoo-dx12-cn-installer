/// Public nodes downloaded from hubporg/ghproxy-next and compiled into the installer.
/// An empty selection means automatic selection in this order.
pub const EMBEDDED_NODES: &[&str] = &[
    "gh.dpik.top",
    "github.tbap.top",
    "ghfile.geekertao.top",
    "ghproxy.net",
    "gh-proxy.com",
    "cdn.gh-proxy.com",
    "github.dpik.top",
    "j.1lin.dpdns.org",
    "github.starrlzy.cn",
    "github-proxy.memory-echoes.cn",
    "git.yylx.win",
    "ghm.078465.xyz",
    "gh.927223.xyz",
    "ghf.xn--eqrr82bzpe.top",
    "gh.felicity.ac.cn",
    "gh.bugdey.us.kg",
    "cdn.akaere.online",
    "jiashu.1win.eu.org",
    "tvv.tw",
    "j.1win.ggff.net",
    "gitproxy.127731.xyz",
    "gh.inkchills.cn",
    "gh.catmak.name",
    "down.mxw.xx.kg",
    "down.mxw.qzz.io",
    "github.mxw.qzz.io",
    "gh.acmsz.top",
    "gh.jjj.gv.uy",
    "slink.ltd",
    "github.tmby.shop",
    "ghpr.cc",
    "gh.tryxd.cn",
    "gitproxy.click",
    "github.chenc.dev",
    "gh.ddlc.top",
    "gitproxy.mrhjx.cn",
    "gh.sixyin.com",
    "gh.monlor.com",
    "ghpxy.hwinzniej.top",
    "git.669966.xyz",
    "ghfast.top",
    "gh.jasonzeng.dev",
    "github.geekery.cn",
    "gp.zkitefly.eu.org",
    "fastgit.cc",
    "ghproxy.1888866.xyz",
    "ghp.arslantu.xyz",
    "github.ednovas.xyz",
    "ghproxy.cxkpro.top",
    "github.xxlab.tech",
    "gh.idayer.com",
    "free.cn.eu.org",
    "gh.chjina.com",
    "ghp.keleyaa.com",
    "proxy.yaoyaoling.net",
    "ghproxy.monkeyray.net",
    "gh.noki.icu",
    "g.blfrp.cn",
    "githubdog.com",
    "gh.meali.top",
    "777.z321.cc.cd",
    "gg.z321.cc.cd",
    "g.z321.cc.cd",
    "js.jiangss.shop",
    "gap.andyjin.website",
    "gh.my-website.ccwu.cc",
    "github.ikgy.top",
    "gh.07150721.xyz",
    "cfgh.ikgy.top",
    "xsadwsd.kdns.fr",
    "gh.ruan.dpdns.org",
    "ghproxy.felicity.land",
    "github.nswrz.cn",
    "gh.zhai.edu.pl",
    "gh.qfmc0721.cc.cd",
    "github-cf.947563.xyz",
    "github.gohj99.site",
    "githubproxy.gohj99.site",
    "ghproxy.icu",
    "ghgo.de5.net",
    "gh.beimengvv.xyz",
    "eogh.719831.xyz",
    "mousegithubproxy.cc.cd",
    "pull.525301.xyz",
    "pull.bhop.si",
    "rapidgit.jjda.de5.net",
];

pub fn node_choices() -> Vec<String> {
    std::iter::once("自动选择加速节点".to_owned())
        .chain(EMBEDDED_NODES.iter().map(|node| (*node).to_owned()))
        .collect()
}

pub fn node_url(node: &str, url: &str) -> String {
    format!("https://{node}/{url}")
}

pub fn ordered_urls(url: &str, mirror: bool, selected: &str) -> Vec<String> {
    let mut urls = Vec::new();
    if mirror {
        if !selected.is_empty() {
            add_node(&mut urls, selected, url);
        }
        for node in EMBEDDED_NODES {
            if urls.len() >= 7 {
                break;
            }
            add_node(&mut urls, node, url);
        }
        urls.push(url.to_owned());
    } else {
        urls.push(url.to_owned());
        if !selected.is_empty() {
            add_node(&mut urls, selected, url);
        }
        for node in EMBEDDED_NODES {
            if urls.len() >= 8 {
                break;
            }
            add_node(&mut urls, node, url);
        }
    }
    urls
}

fn add_node(urls: &mut Vec<String>, node: &str, url: &str) {
    if node.is_empty() {
        return;
    }
    let candidate = node_url(node, url);
    if !urls.iter().any(|known| known == &candidate) {
        urls.push(candidate);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embeds_public_nodes_and_deduplicates_manual_choice() {
        assert!(EMBEDDED_NODES.contains(&"gh-proxy.com"));
        assert_eq!(node_choices()[0], "自动选择加速节点");
        let urls = ordered_urls("https://github.com/a.zip", true, "gh-proxy.com");
        assert_eq!(urls[0], "https://gh-proxy.com/https://github.com/a.zip");
        assert_eq!(
            urls.iter()
                .filter(|url| **url == node_url("gh-proxy.com", "https://github.com/a.zip"))
                .count(),
            1
        );
        assert!(
            urls.last()
                .is_some_and(|url| url == "https://github.com/a.zip")
        );
        assert_eq!(urls.len(), 8);
        let official_first = ordered_urls("https://github.com/a.zip", false, "gh-proxy.com");
        assert_eq!(official_first[0], "https://github.com/a.zip");
        assert_eq!(
            official_first[1],
            "https://gh-proxy.com/https://github.com/a.zip"
        );
        assert_eq!(official_first.len(), 8);
    }
}
