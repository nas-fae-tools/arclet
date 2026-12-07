fn main() {
    println!("cargo:rerun-if-env-changed=NASDIAG_BUILD_REVISION");
    if let Ok(revision) = std::env::var("NASDIAG_BUILD_REVISION") {
        assert!(
            revision.len() == 40
                && revision
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        );
        println!("cargo:rustc-env=NASDIAG_BUILD_REVISION={revision}");
    }
    for name in ["NASDIAG_BETA_VERSION", "NASDIAG_BETA_PUBLIC_KEY"] {
        println!("cargo:rerun-if-env-changed={name}");
        if let Ok(value) = std::env::var(name) {
            assert!(
                !value.is_empty()
                    && value
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b".-+/=".contains(&b))
            );
            println!("cargo:rustc-env={name}={value}");
        }
    }
    // 报告 CSS/JS 直接取自现版，编译期嵌入；生成报告不需要 Go 或网络。
    let root = std::path::Path::new("../../internal/analyzer");
    let source = std::fs::read_to_string(root.join("main.go"))
        .expect("读取现版报告源码")
        .replace("\r\n", "\n");
    let css = source
        .split_once("<style>\n")
        .expect("报告样式起点")
        .1
        .split_once("` + reportInteractionsCSS + `")
        .expect("报告样式终点")
        .0;
    let js = source
        .split_once("<script>\n")
        .expect("报告脚本起点")
        .1
        .split_once("` + reportInteractionsJS + `")
        .expect("报告脚本终点")
        .0;
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    std::fs::write(
        out.join("report.css"),
        format!(
            "{css}{}",
            std::fs::read_to_string(root.join("report_interactions.css")).unwrap()
        ),
    )
    .unwrap();
    let diag = std::fs::read_to_string(root.join("diag.go"))
        .expect("读取原工单模板")
        .replace("\r\n", "\n");
    for (marker, name) in [
        ("basicInfo := fmt.Sprintf(`", "basic-info.txt"),
        ("afterSalesInfo := fmt.Sprintf(`", "after-sales.txt"),
    ] {
        let template = diag
            .split_once(marker)
            .expect("原模板起点")
            .1
            .split_once('`')
            .expect("原模板终点")
            .0;
        std::fs::write(out.join(name), template).expect("嵌入原工单模板");
    }
    std::fs::write(
        out.join("report.js"),
        format!(
            "{js}{}",
            std::fs::read_to_string(root.join("report_interactions.js")).unwrap()
        ),
    )
    .unwrap();
    for name in [
        "main.go",
        "report_interactions.css",
        "report_interactions.js",
        "diag.go",
    ] {
        println!("cargo:rerun-if-changed={}", root.join(name).display());
    }
    // 和 WinUI 从同一份源码取得两代发布公钥，避免独立维护信任锚。
    let client = "../../desktop/Ugreen.Desktop/UpdateClient.cs";
    println!("cargo:rerun-if-changed={client}");
    let source = std::fs::read_to_string(client).expect("读取 WinUI 更新公钥");
    for name in ["ManifestPublicKey", "ManifestPublicKeyV2"] {
        let marker = format!("const string {name} = \"");
        let key = source
            .split_once(&marker)
            .unwrap()
            .1
            .split_once('"')
            .unwrap()
            .0;
        println!("cargo:rustc-env={name}={key}");
    }
    tauri_build::build();
}
