// Embeds the Windows resources: the app icon (shown in the taskbar, title bar and in
// Explorer's file lists), version information, and a manifest that turns on Common
// Controls v6 (the modern look for the tree and list), DPI awareness for each
// monitor (for the main one only, before Windows 10 version 1703) and long paths.
// Also the layouts of the tabs of the Folder Options dialog, shown by options.rs, and of the
// Choose Details dialog, shown by details.rs.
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

/// Resource ids 2 to 4: the tabs of Folder Options, as in File Explorer. Windows makes the
/// dialog around them. The styles are WS_CHILD, WS_DISABLED, WS_CAPTION (which names the tab) and
/// DS_SHELLFONT, as numbers so that no SDK headers are needed. Those of the list, which is filled
/// in by options.rs, are WS_CHILD, WS_VISIBLE, WS_BORDER, WS_TABSTOP, TVS_FULLROWSELECT and
/// TVS_SHOWSELALWAYS, those of the pictures are WS_CHILD, WS_VISIBLE and SS_ICON, and those of
/// the drop-down list are WS_CHILD, WS_VISIBLE, WS_VSCROLL, WS_TABSTOP and CBS_DROPDOWNLIST. The tick
/// boxes with two lines of text are BS_TOP and BS_MULTILINE.
///
/// Id 5 is the Choose Details dialog, for details.rs. Its styles are WS_POPUP, WS_CAPTION,
/// WS_SYSMENU, DS_MODALFRAME, DS_SHELLFONT and DS_CENTER, which opens it in the middle of the screen
/// that the window is on, as in File Explorer. Those of its list are WS_CHILD, WS_VISIBLE,
/// WS_BORDER, WS_TABSTOP, LVS_REPORT, LVS_SINGLESEL, LVS_SHOWSELALWAYS and LVS_NOCOLUMNHEADER,
/// that of the box for the width is ES_NUMBER, and that of the line SS_ETCHEDHORZ.
const DIALOGS: &str = r#"
2 DIALOGEX 0, 0, 240, 209
STYLE 0x48C00048
CAPTION "General"
FONT 9, "Segoe UI", 400, 0, 1
BEGIN
    LTEXT "&Open RS File Explorer to:", -1, 7, 9, 96, 10
    CONTROL "", 140, "ComboBox", 0x50210003, 106, 7, 127, 60
    GROUPBOX "Browse folders", -1, 7, 26, 226, 40
    CONTROL "", 112, "Static", 0x50000003, 14, 38, 20, 20
    AUTORADIOBUTTON "Open each folder in the sa&me window", 110, 42, 36, 184, 12, 0x00030000
    AUTORADIOBUTTON "Open each folder in its own &window", 111, 42, 49, 184, 12
    GROUPBOX "Click items as follows", -1, 7, 71, 226, 66, 0x00020000
    CONTROL "", 124, "Static", 0x50000003, 14, 83, 20, 20
    AUTORADIOBUTTON "&Single-click to open an item (point to select)", 120, 42, 81, 184, 12, 0x00030000
    AUTORADIOBUTTON "&Double-click to open an item (single-click to select)", 121, 42, 120, 184, 12
    AUTORADIOBUTTON "Underline icon titles consistent with my &browser", 122, 54, 94, 172, 12, 0x00030000
    AUTORADIOBUTTON "Underline icon titles only when I &point at them", 123, 54, 107, 172, 12
    GROUPBOX "Privacy", -1, 7, 142, 226, 60, 0x00020000
    CONTROL "", 153, "Static", 0x50000003, 14, 154, 20, 20
    AUTOCHECKBOX "Show &recently used files", 150, 42, 152, 184, 12, 0x00030000
    AUTOCHECKBOX "Show &frequently used folders", 151, 42, 165, 184, 12
    LTEXT "Clear history, also in File Explorer", -1, 42, 185, 136, 10
    PUSHBUTTON "&Clear", 152, 183, 182, 43, 14
END
3 DIALOGEX 0, 0, 240, 209
STYLE 0x48C00048
CAPTION "View"
FONT 9, "Segoe UI", 400, 0, 1
BEGIN
    GROUPBOX "Folder views", -1, 7, 7, 226, 50
    CONTROL "", 103, "Static", 0x50000003, 14, 19, 20, 20
    LTEXT "You can apply this view (such as Details or Icons) to all folders of this type.", -1, 42, 17, 184, 20
    PUSHBUTTON "App&ly to Folders", 101, 42, 38, 68, 14
    PUSHBUTTON "&Reset Folders", 102, 118, 38, 68, 14
    LTEXT "&Advanced settings:", -1, 7, 63, 226, 10
    CONTROL "", 100, "SysTreeView32", 0x50811020, 7, 75, 226, 127
END
4 DIALOGEX 0, 0, 240, 168
STYLE 0x48C00048
CAPTION "Search"
FONT 9, "Segoe UI", 400, 0, 1
BEGIN
    GROUPBOX "How to search", -1, 7, 7, 226, 42
    AUTOCHECKBOX "&Don't use the index when searching in file folders for system files (searches might take longer)", 130, 14, 20, 212, 22, 0x00002400
    GROUPBOX "When searching non-indexed locations", -1, 7, 56, 226, 74
    AUTOCHECKBOX "Include s&ystem directories", 131, 14, 69, 212, 12
    AUTOCHECKBOX "Include &compressed files (ZIP, CAB...)", 132, 14, 84, 212, 12
    AUTOCHECKBOX "Always &search file names and contents (this might take several minutes)", 133, 14, 101, 212, 22, 0x00002400
END
5 DIALOGEX 0, 0, 230, 268
STYLE 0x80C808C8
CAPTION "Choose Details"
FONT 9, "Segoe UI", 400, 0, 1
BEGIN
    LTEXT "Select the details you want to display for the items in this folder.", -1, 7, 7, 216, 10
    LTEXT "&Details:", -1, 7, 24, 150, 10
    CONTROL "", 200, "SysListView32", 0x5081400D, 7, 35, 155, 165
    PUSHBUTTON "Move &Up", 201, 169, 35, 54, 14
    PUSHBUTTON "Move Dow&n", 202, 169, 53, 54, 14
    PUSHBUTTON "&Show", 203, 169, 71, 54, 14
    PUSHBUTTON "&Hide", 204, 169, 89, 54, 14
    LTEXT "&Width of selected column (in pixels):", -1, 7, 210, 130, 10
    EDITTEXT 205, 138, 207, 24, 14, 0x00002000
    CONTROL "", -1, "Static", 0x50000010, 7, 231, 216, 1
    DEFPUSHBUTTON "OK", 1, 111, 247, 54, 14
    PUSHBUTTON "Cancel", 2, 169, 247, 54, 14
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
        .append_rc_content(DIALOGS);
    res.compile()
        .expect("couldn't compile the Windows resources (icon, manifest)");
}
