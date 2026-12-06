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
