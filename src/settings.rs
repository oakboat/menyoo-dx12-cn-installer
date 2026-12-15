use crate::engine::{Options, app_data};
use anyhow::Result;
use std::{fs, io::Write};

pub fn load() -> Result<Options> {
    let path = app_data()?.join("settings.json");
    if !path.exists() {
        return Ok(Options::default());
    }
    let mut options: Options = serde_json::from_slice(&fs::read(path)?)?;
    options.page = options.page.clamp(0, 2);
    options.mode = options.mode.clamp(0, 2);
    options.proxy = options.proxy.clamp(0, 3);
    if !options.node.is_empty() && !crate::proxy::EMBEDDED_NODES.contains(&options.node.as_str()) {
        options.node.clear();
    }
    Ok(options)
}

pub fn save(options: &Options) -> Result<()> {
    let directory = app_data()?;
    fs::create_dir_all(&directory)?;
    let mut file = tempfile::NamedTempFile::new_in(&directory)?;
    file.write_all(&serde_json::to_vec_pretty(options)?)?;
    file.as_file().sync_all()?;
    file.persist(directory.join("settings.json"))
        .map_err(|error| error.error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_preferences_round_trip() -> Result<()> {
        let options: Options = serde_json::from_str("{}")?;
        assert!(options.mirror && options.chinese);
        assert!(options.open_key.is_empty());
        let options = Options {
            target: "D:\\中文路径".into(),
            proxy: 2,
            open_key: "F4".into(),
            node: "gh-proxy.com".into(),
            ..options
        };
        save(&options)?;
        assert_eq!(load()?, options);
        Ok(())
    }
}
