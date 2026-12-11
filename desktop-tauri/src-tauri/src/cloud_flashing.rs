//! 一次主动操作只允许一次有副作用 GET。短期链接归云端窗口所有，绝不写入会话元数据。
use super::*;
use nasdiag_tauri::{
    engine::DocumentSave,
    flashing::{self as data, Reconciliation, WhitelistPages, WhitelistRow, WhitelistSnapshot},
};

#[derive(Default)]
pub(super) struct State {
    next: u64,
    pending: Option<Pending>,
    confirming_discard: bool,
}

pub(super) async fn confirm_discard(app: &AppHandle) -> Result<bool, String> {
    let cloud = app.state::<Cloud>();
    {
        let mut state = cloud.flashing.lock().unwrap();
        if cloud.flashing_busy.load(Ordering::Acquire) {
            return Ok(false);
        }
        if state.confirming_discard {
            return Ok(false);
        }
        state.confirming_discard = true;
    }
    let (sender, receiver) = tokio::sync::oneshot::channel();
    let mut dialog = app.dialog().message("本次刷机包链接尚未完成保存。放弃后将清除待保存链接；后台已创建的白名单不会撤销。是否放弃？")
        .title("放弃刷机包链接操作")
        .buttons(tauri_plugin_dialog::MessageDialogButtons::OkCancelCustom("放弃".into(), "保留操作".into()));
    if let Some(window) = app.get_webview_window("cloud") {
        dialog = dialog.parent(&window);
    }
    dialog.show(move |confirmed| {
        let _ = sender.send(confirmed);
    });
    let result = receiver
        .await
        .map_err(|_| "确认窗口已关闭，待保存链接已保留。".to_owned());
    cloud.flashing.lock().unwrap().confirming_discard = false;
    result
}

struct Pending {
    id: u64,
    serial: String,
    root: String,
    customer: String,
    prepared: Arc<DocumentSave>,
    attempted: bool,
    link: Option<String>,
    candidate: Option<WhitelistRow>,
}

struct Operation<'a>(&'a Cloud);
impl Drop for Operation<'_> {
    fn drop(&mut self) {
        self.0.flashing_busy.store(false, Ordering::Release);
        self.0.finish_batch();
    }
}

fn enter(cloud: &Cloud) -> Result<Operation<'_>, String> {
    let state = cloud.flashing.lock().unwrap();
    if state.confirming_discard {
        return Err("请先完成放弃操作确认。".into());
    }
    if cloud.active.swap(true, Ordering::AcqRel) {
        return Err("云端操作正在处理，请等待结束后重试。".into());
    }
    cloud.flashing_busy.store(true, Ordering::Release);
    Ok(Operation(cloud))
}

fn generation_client() -> Result<Client, String> {
    http_client_builder(30)
        .retry(reqwest::retry::never())
        .build()
        .map_err(|_| "无法准备生成请求；未自动重试。".into())
}

pub(super) fn pending(cloud: &Cloud) -> bool {
    cloud.flashing.lock().unwrap().pending.is_some()
}

pub(super) fn discard(cloud: &Cloud) -> Result<(), String> {
    let mut state = cloud.flashing.lock().unwrap();
    if cloud.flashing_busy.load(Ordering::Acquire) {
        return Err("正在生成或保存刷机包链接，请等待操作结束。".into());
    }
    state.pending = None;
    Ok(())
}

fn ensure_session(cloud: &Cloud, session: &Arc<Session>) -> Result<(), String> {
    if cloud
        .state
        .lock()
        .unwrap()
        .session
        .as_ref()
        .is_none_or(|current| !Arc::ptr_eq(current, session))
    {
        return Err("日志平台会话已更换，已停止本次操作，请重新登录后核对。".into());
    }
    Ok(())
}

async fn response(
    cloud: &Cloud,
    session: &Arc<Session>,
    response: Response,
) -> Result<Value, String> {
    let status = response.status();
    let body = if status.is_success() {
        Some(json_body(response).await?)
    } else {
        None
    };
    let unauthorized = status == 401
        || body
            .as_ref()
            .is_some_and(|body| field(body, "code") == "401");
    ensure_session(cloud, session)?;
    if unauthorized {
        let mut state = cloud.state.lock().unwrap();
        if state
            .session
            .as_ref()
            .is_none_or(|current| !Arc::ptr_eq(current, session))
        {
            return Err("日志平台会话已更换，请使用当前账号重新核对。".into());
        }
        state.session = None;
        state.expired = true;
        state.auth_error.clear();
        if let Err(error) = cloud.remember(state.remember, None) {
            state.auth_error = error;
        }
        return Err(AUTH_EXPIRED.into());
    }
    if status == 403
        || body
            .as_ref()
            .is_some_and(|body| field(body, "code") == "403")
    {
        return Err(
            "当前账号没有白名单操作权限，请联系平台管理员；重新登录不会自动补足权限。".into(),
        );
    }
    if !status.is_success() {
        return Err(format!(
            "白名单请求失败（HTTP {}），请核对权限或网络；未自动重试。",
            status.as_u16()
        ));
    }
    let body = body.ok_or("白名单响应缺失。")?;
    if field(&body, "code") != "200" {
        return Err("白名单服务未确认成功，请在官方页面人工核对；未自动重试。".into());
    }
    Ok(body)
}

async fn whitelist(
    cloud: &Cloud,
    session: &Arc<Session>,
    serial: &str,
) -> Result<WhitelistSnapshot, String> {
    let read = async {
        let first = whitelist_once(cloud, session, serial).await?;
        let second = whitelist_once(cloud, session, serial).await?;
        Ok::<_, String>((first, second))
    };
    let (first, second) = tokio::time::timeout(Duration::from_secs(45), read)
        .await
        .map_err(|_| "白名单完整核对超过 45 秒，已停止；未自动重试生成，请人工核对平台。")??;
    if first != second {
        return Err(
            "白名单在读取期间发生变化，无法建立可靠对照；已停止，请人工核对后重新主动操作。".into(),
        );
    }
    Ok(second)
}

async fn whitelist_once(
    cloud: &Cloud,
    session: &Arc<Session>,
    serial: &str,
) -> Result<WhitelistSnapshot, String> {
    let mut pages = WhitelistPages::new(serial, 50)?;
    for page in 1..=2000 {
        if cloud.stopping.load(Ordering::Acquire) {
            return Err("程序正在退出，已停止白名单对账；后台已生成的链接不会撤销。".into());
        }
        if cloud.isolated {
            return Err("隔离预览禁用生产白名单请求。".into());
        }
        let result = cloud
            .api
            .post(format!("{ORIGIN}prod-api/system/url/list"))
            .bearer_auth(&session.token)
            .json(&json!({"sn":serial,"pageNum":page,"pageSize":50}))
            .send()
            .await
            .map_err(|_| "白名单查询失败，请检查网络；未自动重试生成。")?;
        let body = response(cloud, session, result).await?;
        let complete = pages
            .push(page, &body)
            .map_err(|_| "白名单结构、分页或精确序列号过滤无法核对，已停止；请人工核对平台。")?;
        if complete {
            return pages
                .finish()
                .map_err(|_| "白名单结果不完整，已停止生成。".into());
        }
    }
    Err("白名单超过可安全核对的数量，已停止，请人工核对。".into())
}

pub(super) async fn request(app: &AppHandle, action: &str, args: &Value) -> Result<Value, String> {
    let cloud = app.state::<Cloud>();
    if cloud.isolated {
        return Err("隔离预览禁用生产白名单请求。".into());
    }
    if app.state::<Desktop>().exiting.load(Ordering::SeqCst) {
        return Err("程序正在退出，未开始刷机链接操作。".into());
    }
    if action == "flashing_discard" {
        discard(&cloud)?;
        return Ok(json!(true));
    }
    let _operation = enter(&cloud)?;
    match action {
        "flashing_prepare" | "flashing_retarget" => {
            let serial = data::normalize_serial(args["serial"].as_str().unwrap_or_default())?;
            let root = args["root"].as_str().ok_or("请选择下载目录。")?.to_owned();
            let customer =
                Engine::download_customer(args["customer"].as_str().unwrap_or_default())?
                    .to_owned();
            if action == "flashing_prepare" && pending(&cloud) {
                return Err("请先完成或明确放弃上次刷机链接操作。".into());
            }
            if action == "flashing_retarget" {
                let state = cloud.flashing.lock().unwrap();
                let old = state.pending.as_ref().ok_or("没有待保存的刷机链接。")?;
                if old.serial != serial || old.link.is_none() {
                    return Err("待保存设备不匹配，请核对序列号。".into());
                }
            }
            // 未开始网络副作用的准备意图可以跨登录保留，但会话续接后必须重做路径核对。
            let engine = app.state::<Desktop>().engine.clone();
            // 发布成功、登记失败时优先重试登记；不把新目录设置误当成再生成。
            if action == "flashing_retarget" {
                let recover = engine.clone();
                let recovered = tauri::async_runtime::spawn_blocking(move || {
                    recover.retry_document_registration()
                })
                .await
                .map_err(|_| "文档恢复任务未完成。")??;
                if let Some(document) = recovered {
                    cloud.flashing.lock().unwrap().pending = None;
                    return Ok(saved_result(app, &document));
                }
            }
            let (target_root, target_customer, target_serial) =
                (root.clone(), customer.clone(), serial.clone());
            let prepared = Arc::new(
                tauri::async_runtime::spawn_blocking(move || {
                    engine.prepare_document(&target_root, &target_customer, &target_serial)
                })
                .await
                .map_err(|_| "文档位置核对未完成。")??,
            );
            let mut state = cloud.flashing.lock().unwrap();
            state.next += 1;
            let id = state.next;
            let old = state.pending.take();
            let result = json!({"id":id,"path":prepared.path(),"overwrite":prepared.needs_overwrite(),"serial":serial});
            state.pending = Some(Pending {
                id,
                serial,
                root,
                customer,
                prepared,
                attempted: old.as_ref().is_some_and(|old| old.attempted),
                link: old.as_ref().and_then(|old| old.link.clone()),
                candidate: None,
            });
            Ok(result)
        }
        "flashing_execute" | "flashing_save" | "flashing_accept_candidate" => {
            let id = args["id"].as_u64().ok_or("本次操作已失效，请重新确认。")?;
            let (serial, prepared, attempted, link, candidate) = {
                let state = cloud.flashing.lock().unwrap();
                let pending = state
                    .pending
                    .as_ref()
                    .filter(|pending| pending.id == id)
                    .ok_or("本次操作已失效，请重新确认。")?;
                (
                    pending.serial.clone(),
                    pending.prepared.clone(),
                    pending.attempted,
                    pending.link.clone(),
                    pending.candidate.clone(),
                )
            };
            if action == "flashing_save" && link.is_none() {
                return Err("没有待保存链接，重试保存不会调用生成接口。".into());
            }
            if prepared.needs_overwrite() && args["overwrite"] != true {
                return Err("同名文档尚未确认覆盖，未调用生成。".into());
            }
            if action == "flashing_accept_candidate" {
                let candidate = candidate.ok_or("对账候选已失效，请人工核对平台。")?;
                data::validate_official_link(&candidate.link, &serial)?;
                let mut state = cloud.flashing.lock().unwrap();
                state.pending.as_mut().unwrap().link = Some(candidate.link);
                state.pending.as_mut().unwrap().candidate = None;
            } else if link.is_none() {
                if attempted {
                    return Err("本轮已发送过生成请求，结果未确认；请人工核对，未再次生成。".into());
                }
                let session = cloud.session()?;
                let before = whitelist(&cloud, &session, &serial).await?;
                // 网络等待后再次检查目录及同名身份；不能凭生成前的旧确认覆盖新对象。
                let engine = app.state::<Desktop>().engine.clone();
                let (root, customer) = {
                    let state = cloud.flashing.lock().unwrap();
                    let pending = state.pending.as_ref().unwrap();
                    (pending.root.clone(), pending.customer.clone())
                };
                let sn = serial.clone();
                let fresh = tauri::async_runtime::spawn_blocking(move || {
                    engine.prepare_document(&root, &customer, &sn)
                })
                .await
                .map_err(|_| "文档位置复核未完成。")??;
                if !prepared.same_target(&fresh) {
                    return Err("下载目标已变化，请重新确认同名文件；未调用生成。".into());
                }
                ensure_session(&cloud, &session)?;
                if app.state::<Desktop>().exiting.load(Ordering::SeqCst) {
                    return Err("程序正在退出，未发起生成请求。".into());
                }
                let client = generation_client()?;
                cloud
                    .flashing
                    .lock()
                    .unwrap()
                    .pending
                    .as_mut()
                    .unwrap()
                    .attempted = true;
                // reqwest 默认可能重试协议级错误，这个客户端显式关闭重试和重定向。
                let mut url =
                    Url::parse(&format!("{ORIGIN}prod-api/system/url/generateDownloadUrl"))
                        .map_err(|_| "无法准备官方生成地址。")?;
                url.query_pairs_mut().append_pair("sn", &serial);
                let generated = client.get(url).bearer_auth(&session.token).send().await;
                let generated = match generated {
                    Ok(result) => response(&cloud, &session, result).await.and_then(|body| {
                        body["data"]
                            .as_str()
                            .map(str::to_owned)
                            .ok_or("生成响应结构无法核对。".into())
                    }),
                    Err(_) => Err("生成请求连接中断或超时，后台可能已经生效。".into()),
                };
                match generated {
                    Ok(link) => {
                        data::validate_official_link(&link, &serial)?;
                        cloud
                            .flashing
                            .lock()
                            .unwrap()
                            .pending
                            .as_mut()
                            .unwrap()
                            .link = Some(link);
                    }
                    Err(error) => {
                        // 无论 HTTP 或读响应失败都不再次写；只尝试一次只读对账。
                        let after = whitelist(&cloud, &session, &serial).await;
                        if let Ok(after) = after
                            && let Reconciliation::ConfirmCandidate(row) =
                                data::reconcile(&before, &after)
                        {
                            data::validate_official_link(&row.link, &serial)?;
                            cloud
                                .flashing
                                .lock()
                                .unwrap()
                                .pending
                                .as_mut()
                                .unwrap()
                                .candidate = Some(row.clone());
                            return Ok(
                                json!({"candidate":true,"id":id,"serial":serial,"created":row.created,"warning":"只能确认唯一变化候选，无法排除同事同时操作；它不一定属于本次请求。确认后才保存。"}),
                            );
                        }
                        return Err(format!(
                            "{error} 对账没有可靠的唯一候选，请人工核对官方白名单；本轮不会再次生成。"
                        ));
                    }
                }
            }
            let link = cloud
                .flashing
                .lock()
                .unwrap()
                .pending
                .as_ref()
                .and_then(|pending| pending.link.clone())
                .ok_or("没有待保存链接，请人工核对平台。")?;
            let engine = app.state::<Desktop>().engine.clone();
            let saved = tauri::async_runtime::spawn_blocking(move || {
                engine.save_document(&prepared, true, &link)
            })
            .await
            .unwrap_or_else(|_| Err("文档保存任务未完成，请重试保存，不要再次生成。".into()));
            match saved {
                Ok(document) => {
                    cloud.flashing.lock().unwrap().pending = None;
                    Ok(saved_result(app, &document))
                }
                Err(error) => {
                    Ok(json!({"pending_save":true,"id":id,"error":error,"serial":serial}))
                }
            }
        }
        _ => Err("未知刷机链接操作。".into()),
    }
}

fn saved_result(app: &AppHandle, document: &nasdiag_tauri::engine::Document) -> Value {
    let locate = app
        .state::<Desktop>()
        .engine
        .document_file(&document.id)
        .and_then(|file| {
            app.opener()
                .reveal_item_in_dir(&file.path)
                .map_err(|_| "无法定位文档。".into())
        });
    let locate_error = locate
        .err()
        .map(|_| "文档已保存并登记，但无法定位；可从主窗口再次定位。");
    json!({"saved":true,"document_id":document.id,"locate_error":locate_error})
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{Read, Write},
        net::TcpListener,
    };

    #[tokio::test]
    async fn flashing_operation_rejects_duplicate_clicks_and_releases_busy_on_error() {
        let temporary = tempfile::tempdir().unwrap();
        let cloud = Cloud::new(temporary.path(), true).unwrap();
        let operation = enter(&cloud).unwrap();
        assert!(cloud.active());
        assert!(cloud.flashing_busy.load(Ordering::Acquire));
        assert!(enter(&cloud).is_err());
        assert!(discard(&cloud).is_err());
        drop(operation);
        assert!(!cloud.active());
        assert!(!cloud.flashing_busy.load(Ordering::Acquire));
        cloud.flashing.lock().unwrap().confirming_discard = true;
        assert!(enter(&cloud).is_err());
        assert!(!cloud.active());
    }

    #[tokio::test]
    async fn flashing_generation_client_does_not_follow_redirect_or_retry_service_error() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let worker = std::thread::spawn(move || {
            for reply in [
                "HTTP/1.1 307 Temporary Redirect\r\nLocation: http://127.0.0.1:1/\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
                "HTTP/1.1 503 Service Unavailable\r\nRetry-After: 0\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
            ] {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut request = [0; 2048];
                assert!(stream.read(&mut request).unwrap() > 0);
                stream.write_all(reply.as_bytes()).unwrap();
            }
            listener.set_nonblocking(true).unwrap();
            assert!(listener.accept().is_err());
        });
        let client = generation_client().unwrap();
        let url = format!("http://{address}/synthetic-generation");
        assert_eq!(client.get(&url).send().await.unwrap().status(), 307);
        assert_eq!(client.get(&url).send().await.unwrap().status(), 503);
        worker.join().unwrap();
    }
}
