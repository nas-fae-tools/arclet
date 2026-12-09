use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{fs, io::Write, path::Path, ptr};
use windows_sys::Win32::{
    Foundation::LocalFree,
    Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
    },
};

fn transform(bytes: &[u8], encrypt: bool) -> Result<Vec<u8>, String> {
    let input = CRYPT_INTEGER_BLOB {
        cbData: bytes.len().try_into().map_err(|_| "会话内容过大。")?,
        pbData: bytes.as_ptr().cast_mut(),
    };
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: ptr::null_mut(),
    };
    let result = unsafe {
        if encrypt {
            CryptProtectData(
                &input,
                ptr::null(),
                ptr::null(),
                ptr::null_mut(),
                ptr::null_mut(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &input,
                ptr::null_mut(),
                ptr::null(),
                ptr::null_mut(),
                ptr::null_mut(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        }
    };
    if result == 0 {
        return Err("无法访问当前 Windows 用户的加密会话，请重新登录。".into());
    }
    let data = unsafe {
        let data = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        LocalFree(output.pbData.cast());
        data
    };
    Ok(data)
}

pub fn read(path: &Path) -> Result<Option<Vec<u8>>, String> {
    if !path.exists() {
        return Ok(None);
    }
    nasdiag_tauri::paths::without_links(path)?;
    let bytes = fs::read(path).map_err(|_| "无法读取本地会话，请检查数据目录权限。")?;
    transform(&bytes, false).map(Some)
}

pub fn save(path: &Path, data: Option<&[u8]>) -> Result<(), String> {
    if let Some(data) = data {
        write(path, &transform(data, true)?)
    } else if path.exists() {
        nasdiag_tauri::paths::without_links(path)?;
        fs::remove_file(path).map_err(|_| "无法清除本地会话，请检查数据目录权限。".into())
    } else {
        Ok(())
    }
}

// 旧文件直接存会话。新版也能在没有会话时保存用户明确关闭的偏好。
#[derive(Deserialize)]
#[serde(untagged)]
enum Stored<T> {
    Current { remember: bool, session: Option<T> },
    Legacy(T),
}

pub fn read_account<T: DeserializeOwned>(path: &Path) -> Result<(bool, Option<T>), String> {
    let Some(bytes) = read(path)? else {
        return Ok((true, None));
    };
    match serde_json::from_slice(&bytes).map_err(|_| "本地账号会话格式无效，请重新登录。")?
    {
        Stored::Current { remember, session } => Ok((remember, session.filter(|_| remember))),
        Stored::Legacy(session) => Ok((true, Some(session))),
    }
}

pub fn save_account<T: Serialize>(
    path: &Path,
    remember: bool,
    session: Option<&T>,
) -> Result<(), String> {
    // 保留空账号记录，退出后的下次启动不会从 WinUI 再次导入会话。
    #[derive(Serialize)]
    struct Account<'a, T> {
        remember: bool,
        session: Option<&'a T>,
    }
    let bytes = serde_json::to_vec(&Account {
        remember,
        session: session.filter(|_| remember),
    })
    .map_err(|_| "无法保存账号会话。")?;
    save(path, Some(&bytes))
}

pub fn legacy_account_available(current: &Path, old: &Path) -> bool {
    !current.exists() && old.is_file() && nasdiag_tauri::paths::without_links(old).is_ok()
}

pub fn write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path.parent().ok_or("本地记录路径无效。")?;
    nasdiag_tauri::paths::without_links(parent)?;
    if path.exists() {
        nasdiag_tauri::paths::without_links(path)?;
    }
    let mut file = tempfile::NamedTempFile::new_in(parent).map_err(|_| "无法创建本地记录。")?;
    file.write_all(bytes)
        .and_then(|()| file.as_file().sync_all())
        .map_err(|_| "无法写入本地记录，请检查数据目录权限。")?;
    file.persist(path)
        .map_err(|_| "无法保存本地记录，请检查数据目录权限。")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn account_preferences_and_legacy_sessions_survive_dpapi_round_trip() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("login.dpapi");
        assert_eq!(read_account::<String>(&path).unwrap(), (true, None));
        let session = String::from("synthetic-session");
        let legacy = serde_json::to_vec(&session).unwrap();
        save(&path, Some(&legacy)).unwrap();
        assert_eq!(read_account(&path).unwrap(), (true, Some(session.clone())));

        save_account(&path, false, Some(&session)).unwrap();
        assert_eq!(read_account::<String>(&path).unwrap(), (false, None));
        save_account::<String>(&path, false, None).unwrap();
        assert_eq!(read_account::<String>(&path).unwrap(), (false, None));
        save_account(&path, true, Some(&session)).unwrap();
        assert_eq!(read_account(&path).unwrap(), (true, Some(session)));
        save_account::<String>(&path, true, None).unwrap();
        assert_eq!(read_account::<String>(&path).unwrap(), (true, None));
    }
}
