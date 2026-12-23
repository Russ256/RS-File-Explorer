// Embeds the Windows resources: the app icon (shown in the taskbar, title bar and in
// Explorer's file lists), version information, and a manifest that turns on Common
// Controls v6 (the modern look for the tree and list), DPI awareness for each
// monitor (for the main one only, before Windows 10 version 1703) and long paths.
// Also the layout of the Options dialog, shown by options.rs.
//
// Uses Microsoft's rc.exe from the Windows SDK with the MSVC toolchain, or windres with GNU.

const MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" xmlns:asmv3="urn:schemas-microsoft-com:asm.v3" manifestVersion="1.0">
  <assemblyIdentity name="RsFileExplorer" type="win32" version="1.0.0.0"/>
  <dependency>
    <dependentAssembly>
      <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0"
        processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
    </dependentAssembly>
  </dependency>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
    </application>
  </compatibility>
  <asmv3:application>
    <asmv3:windowsSettings>
      <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true</dpiAware>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2, System</dpiAwareness>
      <longPathAware xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">true</longPathAware>
      <activeCodePage xmlns="http://schemas.microsoft.com/SMI/2019/WindowsSettings">UTF-8</activeCodePage>
    </asmv3:windowsSettings>
  </asmv3:application>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
      </requestedPrivileges>
    </security>
  </trustInfo>
</assembly>
"#;

/// Resource id 2. The styles are WS_POPUP, WS_CAPTION, WS_SYSMENU, DS_MODALFRAME, DS_CENTER
/// and DS_SHELLFONT, as numbers so that no SDK headers are needed.
const OPTIONS_DIALOG: &str = r#"
2 DIALOGEX 0, 0, 220, 162
STYLE 0x80C808C8
CAPTION "Options"
FONT 9, "Segoe UI", 400, 0, 1
BEGIN
    GROUPBOX "Files and folders", -1, 7, 7, 206, 60
    AUTOCHECKBOX "Show &hidden files and folders", 101, 16, 24, 188, 12
    AUTOCHECKBOX "Show a &calendar in the filters of date columns", 102, 16, 40, 188, 12
    GROUPBOX "Window", -1, 7, 71, 206, 62
    AUTOCHECKBOX "Show the &toolbar (cut, copy, paste and so on)", 103, 16, 84, 188, 12
    AUTOCHECKBOX "Show the &Quick access panel", 104, 16, 100, 188, 12
    AUTOCHECKBOX "Show a clicked link's &folder in the tree too", 105, 16, 116, 188, 12
    DEFPUSHBUTTON "OK", 1, 109, 141, 50, 14
    PUSHBUTTON "Cancel", 2, 163, 141, 50, 14
END
"#;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut res = winresource::WindowsResource::new();
    res.set_icon("assets/icon.ico") // resource id 1, loaded by the window in win.rs
        .set("FileDescription", "RS File Explorer")
        .set("ProductName", "RS File Explorer")
        .set_manifest(MANIFEST)
        .append_rc_content(OPTIONS_DIALOG);
    res.compile()
        .expect("couldn't compile the Windows resources (icon, manifest)");
}
