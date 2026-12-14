use anyhow::{Context, Result, ensure};
use std::{
    fs::{self, File, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

pub const OPEN_KEYS: &[&str] = &["", "F4", "F7", "Insert"];

pub fn set_open_key(stuff_dir: &Path, key: &str) -> Result<Option<PathBuf>> {
    let key = OPEN_KEYS
        .iter()
        .copied()
        .find(|option| !option.is_empty() && option.eq_ignore_ascii_case(key))
        .context("请选择 F4、F7 或 Insert 作为菜单打开按键")?;
    let original = fs::read(stuff_dir.join("menyooConfig.ini"))
        .context("无法读取 menyooConfig.ini，请先完成 Menyoo 安装")?;
    let updated = setting_config(&original, b"settings", b"open_key", key.as_bytes())?;
    if original == updated {
        return Ok(None);
    }
    replace_with_backup(stuff_dir, &original, &updated, "before-open-key").map(Some)
}

pub fn set_chinese(stuff_dir: &Path) -> Result<Option<PathBuf>> {
    let language_path = stuff_dir.join("languages/zh-CN.json");
    let pack: serde_json::Value = serde_json::from_reader(
        File::open(&language_path)
            .context("缺少简体中文语言包，请先使用完整官方 ZIP 安装或更新")?,
    )
    .context("简体中文语言包 JSON 格式无效")?;
    ensure!(
        pack["code"] == "zh-CN"
            && pack["strings"]
                .as_object()
                .is_some_and(|strings| !strings.is_empty()),
        "简体中文语言包缺少有效的 code 或 strings 字段"
    );

    let config_path = stuff_dir.join("menyooConfig.ini");
    let original =
        fs::read(&config_path).context("无法读取 menyooConfig.ini，请先完成 Menyoo 安装")?;
    let updated = chinese_config(&original)?;
    if updated == original {
        return Ok(None);
    }

    replace_with_backup(stuff_dir, &original, &updated, "before-chinese").map(Some)
}

fn replace_with_backup(
    stuff_dir: &Path,
    original: &[u8],
    updated: &[u8],
    label: &str,
) -> Result<PathBuf> {
    let config_path = stuff_dir.join("menyooConfig.ini");
    let mut replacement = tempfile::NamedTempFile::new_in(stuff_dir)?;
    replacement.write_all(updated)?;
    replacement.as_file().sync_all()?;
    replacement
        .as_file()
        .set_permissions(fs::metadata(&config_path)?.permissions())?;

    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let backup_path = stuff_dir.join(format!("menyooConfig.ini.{label}-{stamp}.bak"));
    let mut backup = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&backup_path)?;
    backup.write_all(original).context("备份原配置失败")?;
    backup.sync_all()?;
    drop(backup);

    ensure!(
        fs::read(&config_path)? == original,
        "配置文件已被其他程序修改，请退出游戏后重试"
    );
    replacement
        .persist(&config_path)
        .map_err(|error| error.error)
        .context("无法保存菜单配置，请退出游戏并检查配置文件的写入权限")?;
    Ok(backup_path)
}

pub fn decode_config(bytes: &[u8]) -> Result<String> {
    if bytes.starts_with(&[0xff, 0xfe]) || bytes.starts_with(&[0xfe, 0xff]) {
        ensure!(bytes.len().is_multiple_of(2), "UTF-16 配置文件长度异常");
        let little = bytes[0] == 0xff;
        let units: Vec<_> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| {
                if little {
                    u16::from_le_bytes([pair[0], pair[1]])
                } else {
                    u16::from_be_bytes([pair[0], pair[1]])
                }
            })
            .collect();
        return String::from_utf16(&units).context("UTF-16 配置编码无效");
    }
    Ok(String::from_utf8_lossy(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes)).into_owned())
}

pub fn current_language(stuff_dir: &Path) -> Result<String> {
    Ok(config_value(stuff_dir, "ui", "language")?.unwrap_or_else(|| "默认语言".into()))
}

pub fn current_open_key(stuff_dir: &Path) -> Result<String> {
    let Some(value) = config_value(stuff_dir, "settings", "open_key")? else {
        return Ok("F7（默认）".into());
    };
    let key = value.trim_matches(['\'', '"']).to_uppercase();
    let number = key
        .strip_prefix("0X")
        .and_then(|hex| u32::from_str_radix(hex, 16).ok())
        .or_else(|| key.parse::<u32>().ok());
    match number {
        Some(number @ 112..=135) => Ok(format!("F{}", number - 111)),
        Some(45) => Ok("Insert".into()),
        _ if key == "INSERT" => Ok("Insert".into()),
        _ => Ok(value),
    }
}

fn config_value(stuff_dir: &Path, section: &str, name: &str) -> Result<Option<String>> {
    let text = decode_config(&fs::read(stuff_dir.join("menyooConfig.ini"))?)?;
    let mut in_section = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            in_section = line
                .split_once(']')
                .is_some_and(|(header, _)| header[1..].trim().eq_ignore_ascii_case(section));
        } else if in_section
            && let Some((key, value)) = line.split_once('=')
            && key.trim().eq_ignore_ascii_case(name)
        {
            return Ok(Some(
                value
                    .split([';', '#'])
                    .next()
                    .unwrap_or_default()
                    .trim()
                    .to_owned(),
            ));
        }
    }
    Ok(None)
}

pub fn validate_backup(bytes: &[u8]) -> Result<()> {
    let text = decode_config(bytes)?;
    ensure!(
        !text.contains('\0')
            && text.lines().any(|line| {
                let line = line.trim();
                line.starts_with('[') && line.contains(']')
            }),
        "所选备份缺少 INI 配置节，请选择 menyooConfig.ini 的备份"
    );
    Ok(())
}

pub fn restore_config(stuff_dir: &Path, bytes: &[u8]) -> Result<PathBuf> {
    validate_backup(bytes)?;
    let original = fs::read(stuff_dir.join("menyooConfig.ini"))
        .context("无法读取当前配置，请先安装 Menyoo")?;
    replace_with_backup(stuff_dir, &original, bytes, "before-restore")
}

fn chinese_config(original: &[u8]) -> Result<Vec<u8>> {
    setting_config(original, b"ui", b"language", b"zh-CN")
}

fn setting_config(original: &[u8], section: &[u8], key: &[u8], value: &[u8]) -> Result<Vec<u8>> {
    let utf16_le = original.starts_with(&[0xff, 0xfe]);
    let utf16_be = original.starts_with(&[0xfe, 0xff]);
    if utf16_le || utf16_be {
        ensure!(original.len() % 2 == 0, "UTF-16 配置文件长度异常");
        let units: Vec<_> = original[2..]
            .chunks_exact(2)
            .map(|pair| {
                if utf16_le {
                    u16::from_le_bytes([pair[0], pair[1]])
                } else {
                    u16::from_be_bytes([pair[0], pair[1]])
                }
            })
            .collect();
        let text = String::from_utf16(&units).context("UTF-16 配置文件编码无效")?;
        let updated = update_setting_lines(text.as_bytes(), section, key, value);
        let text = String::from_utf8(updated)?;
        let mut result = original[..2].to_vec();
        for unit in text.encode_utf16() {
            let bytes = if utf16_le {
                unit.to_le_bytes()
            } else {
                unit.to_be_bytes()
            };
            result.extend_from_slice(&bytes);
        }
        return Ok(result);
    }

    let (bom, content) = if original.starts_with(b"\xef\xbb\xbf") {
        original.split_at(3)
    } else {
        original.split_at(0)
    };
    let mut result = bom.to_vec();
    result.extend_from_slice(&update_setting_lines(content, section, key, value));
    Ok(result)
}

fn append_line(output: &mut Vec<u8>, line: &[u8], newline: &[u8]) {
    if !output.is_empty() && !output.ends_with(b"\n") {
        output.extend_from_slice(newline);
    }
    output.extend_from_slice(line);
    output.extend_from_slice(newline);
}

fn update_setting_lines(
    original: &[u8],
    section: &[u8],
    key: &[u8],
    replacement: &[u8],
) -> Vec<u8> {
    let entry = [key, b" = ", replacement].concat();
    let newline: &[u8] = if original.windows(2).any(|pair| pair == b"\r\n") {
        b"\r\n"
    } else {
        b"\n"
    };
    let mut output = Vec::with_capacity(original.len() + 32);
    let mut in_section = false;
    let mut found_section = false;
    let mut found_key = false;
    for line in original.split_inclusive(|byte| *byte == b'\n') {
        let content = line
            .strip_suffix(b"\r\n")
            .or_else(|| line.strip_suffix(b"\n"))
            .unwrap_or(line);
        let trimmed = content.trim_ascii();
        if trimmed.starts_with(b"[") {
            if let Some(end) = trimmed.iter().position(|byte| *byte == b']') {
                if in_section && !found_key {
                    append_line(&mut output, &entry, newline);
                }
                in_section = trimmed[1..end].trim_ascii().eq_ignore_ascii_case(section);
                found_section |= in_section;
                found_key = false;
            }
        }
        if in_section {
            if let Some(equals) = content.iter().position(|byte| *byte == b'=') {
                if content[..equals].trim_ascii().eq_ignore_ascii_case(key) {
                    let value = &content[equals + 1..];
                    let start = equals + 1 + value.len() - value.trim_ascii_start().len();
                    let rest = &content[start..];
                    let comment = rest
                        .iter()
                        .position(|byte| matches!(byte, b';' | b'#'))
                        .unwrap_or(rest.len());
                    let end = start + rest[..comment].trim_ascii_end().len();
                    output.extend_from_slice(&line[..start]);
                    output.extend_from_slice(replacement);
                    if end == start && comment < rest.len() {
                        output.push(b' ');
                    }
                    output.extend_from_slice(&line[end..]);
                    found_key = true;
                    continue;
                }
            }
        }
        output.extend_from_slice(line);
    }
    if !found_section {
        append_line(&mut output, &[b"[", section, b"]"].concat(), newline);
        append_line(&mut output, &entry, newline);
    } else if in_section && !found_key {
        append_line(&mut output, &entry, newline);
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_key_edit_preserves_other_settings_and_creates_reversible_backup() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("menyooConfig.ini");
        let original = b"; \xd6\xd0\xce\xc4\r\n[Settings] ; keys\r\n Open_Key = 118  ; F7\r\nmouse_support=true\r\n[ui]\nlanguage=zh-CN\nopen_key=F9\n";
        fs::write(&path, original)?;
        let backup = set_open_key(directory.path(), "F4")?.context("缺少按键修改备份")?;
        assert_eq!(fs::read(&backup)?, original);
        let expected = b"; \xd6\xd0\xce\xc4\r\n[Settings] ; keys\r\n Open_Key = F4  ; F7\r\nmouse_support=true\r\n[ui]\nlanguage=zh-CN\nopen_key=F9\n";
        assert_eq!(fs::read(&path)?, expected);
        assert_eq!(current_open_key(directory.path())?, "F4");
        assert!(set_open_key(directory.path(), "F4")?.is_none());
        assert!(set_open_key(directory.path(), "bad\n[section]").is_err());
        assert_eq!(fs::read(&path)?, expected);
        restore_config(directory.path(), &fs::read(&backup)?)?;
        assert_eq!(fs::read(&path)?, original);
        assert_eq!(current_open_key(directory.path())?, "F7");
        Ok(())
    }

    #[test]
    fn open_key_edit_supports_utf16_bom_and_missing_keys() -> Result<()> {
        for little in [true, false] {
            let directory = tempfile::tempdir()?;
            let mut bytes = if little {
                vec![0xff, 0xfe]
            } else {
                vec![0xfe, 0xff]
            };
            let text = "[settings]\r\nopen_key=118\r\n; 中文注释\r\n[ui]\r\nlanguage=zh-CN\r\n";
            for unit in text.encode_utf16() {
                bytes.extend_from_slice(&if little {
                    unit.to_le_bytes()
                } else {
                    unit.to_be_bytes()
                });
            }
            let path = directory.path().join("menyooConfig.ini");
            fs::write(&path, &bytes)?;
            set_open_key(directory.path(), "Insert")?;
            let updated = fs::read(path)?;
            assert_eq!(updated[..2], bytes[..2]);
            assert_eq!(
                decode_config(&updated)?,
                text.replace("open_key=118", "open_key=Insert")
            );
            assert_eq!(current_open_key(directory.path())?, "Insert");
        }
        assert_eq!(
            setting_config(b"", b"settings", b"open_key", b"F4")?,
            b"[settings]\nopen_key = F4\n"
        );
        assert_eq!(
            setting_config(
                b"\xef\xbb\xbf[settings]\nopen_key=F7\nopen_key=118\n",
                b"settings",
                b"open_key",
                b"F4"
            )?,
            b"\xef\xbb\xbf[settings]\nopen_key=F4\nopen_key=F4\n"
        );
        Ok(())
    }

    #[test]
    fn reads_named_and_numeric_open_keys() -> Result<()> {
        let directory = tempfile::tempdir()?;
        for (value, expected) in [
            ("118", "F7"),
            ("115", "F4"),
            ("45", "Insert"),
            ("0x76", "F7"),
            ("F4", "F4"),
            ("INSERT", "Insert"),
            ("119", "F8"),
        ] {
            fs::write(
                directory.path().join("menyooConfig.ini"),
                format!("[settings]\nopen_key={value}\n"),
            )?;
            assert_eq!(current_open_key(directory.path())?, expected);
        }
        Ok(())
    }

    #[test]
    fn edits_only_ui_language_and_preserves_formatting() -> Result<()> {
        let original = "; 中文注释\r\n[settings]\r\nopen_key = F4\r\nlanguage = custom\r\n[UI] ; 菜单\r\n  Language = en-US  ; 语言\r\n[fonts]\r\ncustom_font_path = 字体.ttf\r\n";
        let expected = original.replace("Language = en-US", "Language = zh-CN");
        assert_eq!(chinese_config(original.as_bytes())?, expected.as_bytes());
        Ok(())
    }

    #[test]
    fn adds_missing_section_and_key() -> Result<()> {
        for (input, expected) in [
            ("", "[ui]\nlanguage = zh-CN\n"),
            (
                "[settings]\nopen_key=F4",
                "[settings]\nopen_key=F4\n[ui]\nlanguage = zh-CN\n",
            ),
            (
                "[ui]\nscale=1\n[other]\nvalue=2\n",
                "[ui]\nscale=1\nlanguage = zh-CN\n[other]\nvalue=2\n",
            ),
            ("[ui]\n", "[ui]\nlanguage = zh-CN\n"),
            (
                "[ui]\nlanguage=  # default",
                "[ui]\nlanguage=  zh-CN # default",
            ),
        ] {
            assert_eq!(chinese_config(input.as_bytes())?, expected.as_bytes());
        }
        Ok(())
    }

    #[test]
    fn preserves_bom_utf16_and_legacy_comment_bytes() -> Result<()> {
        let mut utf8 = b"\xef\xbb\xbf".to_vec();
        utf8.extend_from_slice("[ui]\nlanguage = en-US\n; 注释\n".as_bytes());
        let mut expected = b"\xef\xbb\xbf".to_vec();
        expected.extend_from_slice("[ui]\nlanguage = zh-CN\n; 注释\n".as_bytes());
        assert_eq!(chinese_config(&utf8)?, expected);
        for little_endian in [true, false] {
            let mut bytes = if little_endian {
                vec![0xff, 0xfe]
            } else {
                vec![0xfe, 0xff]
            };
            for unit in "[ui]\r\nlanguage = en-US\r\n; 注释\r\n".encode_utf16() {
                bytes.extend_from_slice(&if little_endian {
                    unit.to_le_bytes()
                } else {
                    unit.to_be_bytes()
                });
            }
            let updated = chinese_config(&bytes)?;
            assert_eq!(&updated[..2], &bytes[..2]);
            let units: Vec<_> = updated[2..]
                .chunks_exact(2)
                .map(|pair| {
                    if little_endian {
                        u16::from_le_bytes([pair[0], pair[1]])
                    } else {
                        u16::from_be_bytes([pair[0], pair[1]])
                    }
                })
                .collect();
            assert_eq!(
                String::from_utf16(&units)?,
                "[ui]\r\nlanguage = zh-CN\r\n; 注释\r\n"
            );
        }
        let legacy = b"; \xd6\xd0\xce\xc4\r\n[ui]\r\nlanguage = en-US\r\n";
        assert_eq!(
            chinese_config(legacy)?,
            b"; \xd6\xd0\xce\xc4\r\n[ui]\r\nlanguage = zh-CN\r\n"
        );
        Ok(())
    }

    #[test]
    fn updates_duplicate_keys_and_is_idempotent() -> Result<()> {
        let original = b"[ui]\nlanguage=en-US\nlanguage=fr-FR\n[ui]\nlanguage=\"en-US\"\n";
        let updated = chinese_config(original)?;
        assert_eq!(
            updated,
            b"[ui]\nlanguage=zh-CN\nlanguage=zh-CN\n[ui]\nlanguage=zh-CN\n"
        );
        assert_eq!(chinese_config(&updated)?, updated);
        Ok(())
    }

    #[test]
    fn backs_up_configuration_and_requires_language_pack() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let config = directory.path().join("menyooConfig.ini");
        let original = b"[settings]\nopen_key=F4\n[ui]\nlanguage=en-US\n";
        fs::write(&config, original)?;
        assert!(set_chinese(directory.path()).is_err());
        assert_eq!(fs::read(&config)?, original);
        fs::create_dir(directory.path().join("languages"))?;
        fs::write(
            directory.path().join("languages/zh-CN.json"),
            br#"{"code":"zh-CN","strings":{"Settings":"test"}}"#,
        )?;
        let backup = set_chinese(directory.path())?.context("配置未创建备份")?;
        assert_eq!(fs::read(backup)?, original);
        assert_eq!(
            fs::read(&config)?,
            b"[settings]\nopen_key=F4\n[ui]\nlanguage=zh-CN\n"
        );
        assert!(set_chinese(directory.path())?.is_none());
        Ok(())
    }

    #[test]
    fn restore_backs_up_current_bytes_and_reads_utf16_status() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let config = directory.path().join("menyooConfig.ini");
        let original = b"[ui]\r\nlanguage=zh-CN\r\n";
        fs::write(&config, original)?;
        let mut restored = vec![0xff, 0xfe];
        for unit in "[ui]\r\nlanguage=en-US ; test\r\n".encode_utf16() {
            restored.extend_from_slice(&unit.to_le_bytes());
        }
        let backup = restore_config(directory.path(), &restored)?;
        assert_eq!(fs::read(backup)?, original);
        assert_eq!(fs::read(&config)?, restored);
        assert_eq!(current_language(directory.path())?, "en-US");
        assert!(restore_config(directory.path(), b"invalid backup").is_err());
        assert_eq!(fs::read(&config)?, restored);
        Ok(())
    }
}
