fn main() {
    #[cfg(windows)]
    {
        let config = slint_build::CompilerConfiguration::new().with_style("fluent".into());
        slint_build::compile_with_config("ui/app.slint", config)
            .expect("Failed to compile Slint UI");

        if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
            println!("cargo:rerun-if-changed=assets/bladehelper.ico");
            let ver = format!(
                "{}.{}.{}.0",
                env!("CARGO_PKG_VERSION_MAJOR"),
                env!("CARGO_PKG_VERSION_MINOR"),
                env!("CARGO_PKG_VERSION_PATCH")
            );
            let mut res = winresource::WindowsResource::new();
            res.set_icon("assets/bladehelper.ico");
            res.set_language(0x0409);
            res.set("FileDescription", "BladeHelper — Razer Laptop Control UI");
            res.set("ProductName", "BladeHelper");
            res.set("CompanyName", "razer-laptop-tools");
            res.set(
                "LegalCopyright",
                "Copyright (c) 2024-2026 BladeHelper contributors (MIT source; binary GPL-3.0 via Slint)",
            );
            res.set("OriginalFilename", "bladehelper.exe");
            res.set("InternalName", "bladehelper");
            res.set(
                "Comments",
                "Open-source Razer Blade laptop control panel (https://github.com/izacus/blade-helper)",
            );
            res.set_manifest(&format!(
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <assemblyIdentity version="{ver}" processorArchitecture="*" name="razer-laptop-tools.BladeHelper.Win" type="win32"/>
  <description>BladeHelper — Razer Laptop Control UI</description>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
      </requestedPrivileges>
    </security>
  </trustInfo>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}}"/>
      <supportedOS Id="{{1f676c76-80e1-4239-95bb-83d0f6d0da78}}"/>
      <supportedOS Id="{{4a2f28e3-53b9-4441-ba9c-d69d4a4a6e38}}"/>
      <supportedOS Id="{{35138b9a-5d96-4fbd-8e2d-a2440225f93a}}"/>
    </application>
  </compatibility>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/pm</dpiAware>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
      <longPathAware xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">true</longPathAware>
      <activeCodePage xmlns="http://schemas.microsoft.com/SMI/2019/WindowsSettings">UTF-8</activeCodePage>
    </windowsSettings>
  </application>
</assembly>"#
            ));
            res.compile()
                .expect("Failed to embed Windows resources for bladehelper-win");
        }
    }
}
