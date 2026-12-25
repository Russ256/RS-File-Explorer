# Runs the app in a folder of its own, uses it as a person would, and checks
# the disk and the window after each step. Needs a desktop and Windows PowerShell,
# and takes over the mouse and keyboard while it runs.
param(
    [Parameter(Mandatory)] [string] $Exe,
    [Parameter(Mandatory)] [string] $Shots,
    # Also writes the pictures to the log, for a reader that can't download them.
    [switch] $LogShots
)

$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms, System.Drawing, Accessibility, UIAutomationClient, UIAutomationTypes
Add-Type -ReferencedAssemblies Accessibility -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;
using Accessibility;

// Something with a name that can be clicked: a row, a button or an item of a menu.
public class Part {
    public string Name;
    public string Shortcut;
    public int Left, Top, Width, Height;
}

public static class Native {
    delegate bool EnumProc(IntPtr window, IntPtr data);
    [StructLayout(LayoutKind.Sequential)] struct RECT { public int Left, Top, Right, Bottom; }

    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] public static extern void keybd_event(byte key, byte scan, uint flags, UIntPtr extra);
    [DllImport("user32.dll")] public static extern void mouse_event(uint flags, uint x, uint y, uint data, UIntPtr extra);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr window);
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc each, IntPtr data);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr window);
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr window, out RECT rect);
    [DllImport("user32.dll")] static extern IntPtr SendMessageW(IntPtr window, uint message, IntPtr w, IntPtr l);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern int GetClassNameW(IntPtr window, StringBuilder name, int size);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern IntPtr FindWindowExW(IntPtr parent, IntPtr after, string kind, string title);
    [DllImport("oleacc.dll")]
    static extern int AccessibleObjectFromWindow(IntPtr window, uint part, ref Guid kind,
        [MarshalAs(UnmanagedType.Interface)] out IAccessible found);

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern IntPtr SendMessageW(IntPtr window, uint message, IntPtr size, StringBuilder text);

    // The text of a message box, or null if none with this title is open.
    public static string MessageText(string title) {
        IntPtr box = FindWindowExW(IntPtr.Zero, IntPtr.Zero, "#32770", title);
        if (box == IntPtr.Zero) return null;
        StringBuilder all = new StringBuilder();
        IntPtr label = IntPtr.Zero;
        while ((label = FindWindowExW(box, label, "Static", null)) != IntPtr.Zero) {
            StringBuilder text = new StringBuilder(500);
            SendMessageW(label, 0x000D /* WM_GETTEXT */, (IntPtr)text.Capacity, text);
            all.Append(text);
        }
        return all.ToString();
    }

    static IAccessible Accessible(IntPtr window) {
        Guid kind = typeof(IAccessible).GUID;
        IAccessible all;
        return AccessibleObjectFromWindow(window, 0xFFFFFFFC, ref kind, out all) == 0 ? all : null;
    }

    static void AddParts(IntPtr window, List<Part> parts) {
        IAccessible all = Accessible(window);
        if (all == null) return;
        for (int child = 1; child <= all.accChildCount; child++) AddPart(all, child, parts);
    }

    static void AddPart(IAccessible all, int child, List<Part> parts) {
        try {
            Part part = new Part();
            part.Name = all.get_accName(child);
            if (String.IsNullOrEmpty(part.Name)) return;
            // The shortcut comes after a tab.
            string[] texts = part.Name.Split('\t');
            part.Name = texts[0];
            part.Shortcut = texts.Length > 1 ? texts[1] : "";
            all.accLocation(out part.Left, out part.Top, out part.Width, out part.Height, child);
            parts.Add(part);
        } catch (Exception) { }
    }

    static IntPtr List(IntPtr main) {
        return FindWindowExW(main, IntPtr.Zero, "SysListView32", null);
    }

    public static Part[] Rows(IntPtr main) {
        List<Part> parts = new List<Part>();
        AddParts(List(main), parts);
        return parts.ToArray();
    }

    // The Quick access folders on the Home page, which are in a list of their own. None elsewhere.
    static IntPtr TileList(IntPtr main) {
        return FindWindowExW(main, IntPtr.Zero, "SysListView32", "Quick access");
    }

    public static Part[] Tiles(IntPtr main) {
        List<Part> parts = new List<Part>();
        if (IsWindowVisible(TileList(main))) AddParts(TileList(main), parts);
        return parts.ToArray();
    }

    public static bool HasList(IntPtr main) {
        return IsWindowVisible(List(main));
    }

    // A place on one of the two headings of the Home page, which are above the lists.
    public static int[] HomeHeading(IntPtr main, bool recent) {
        RECT rect;
        GetWindowRect(recent ? List(main) : TileList(main), out rect);
        return new int[] { rect.Left + 20, rect.Top - 22 };
    }

    [DllImport("shell32.dll", CharSet = CharSet.Unicode)]
    static extern void SHAddToRecentDocs(uint kind, string path);
    public static void AddRecent(string path) { SHAddToRecentDocs(3, path); }

    // The rows of the navigation pane: Home, the clouds, Quick access, This PC and Linux.
    public static Part[] TreeRows(IntPtr main) {
        List<Part> parts = new List<Part>();
        IntPtr tree = IntPtr.Zero;
        while ((tree = FindWindowExW(main, tree, "SysTreeView32", null)) != IntPtr.Zero)
            AddTreeParts(tree, Accessible(tree), SendMessageW(tree, 0x110A /* TVM_GETNEXTITEM */, IntPtr.Zero, IntPtr.Zero), parts);
        return parts.ToArray();
    }

    // An item, those after it and what is in them. The numbers that accessibility has for a
    // tree's items aren't used again after items are removed, so they can't just be counted.
    static void AddTreeParts(IntPtr tree, IAccessible all, IntPtr item, List<Part> parts) {
        for (; item != IntPtr.Zero; item = SendMessageW(tree, 0x110A, (IntPtr)1 /* TVGN_NEXT */, item)) {
            AddPart(all, (int)SendMessageW(tree, 0x112B /* TVM_MAPHTREEITEMTOACCID */, item, IntPtr.Zero), parts);
            AddTreeParts(tree, all, SendMessageW(tree, 0x110A, (IntPtr)4 /* TVGN_CHILD */, item), parts);
        }
    }

    // The rows of the list in the Options dialog.
    public static Part[] OptionRows() {
        List<Part> parts = new List<Part>();
        IntPtr box = FindWindowExW(IntPtr.Zero, IntPtr.Zero, "#32770", "Folder Options");
        IntPtr page = IntPtr.Zero;
        while (box != IntPtr.Zero && (page = FindWindowExW(box, page, "#32770", null)) != IntPtr.Zero) {
            IntPtr list = FindWindowExW(page, IntPtr.Zero, "SysTreeView32", null);
            if (list != IntPtr.Zero && IsWindowVisible(list)) AddParts(list, parts);
        }
        return parts.ToArray();
    }

    // The tabs of the Folder Options dialog.
    public static Part[] OptionTabs() {
        List<Part> parts = new List<Part>();
        IntPtr box = FindWindowExW(IntPtr.Zero, IntPtr.Zero, "#32770", "Folder Options");
        if (box != IntPtr.Zero) AddParts(FindWindowExW(box, IntPtr.Zero, "SysTabControl32", null), parts);
        return parts.ToArray();
    }

    // The middle of a button of the Folder Options dialog or its tabs, whether it can be clicked
    // and whether it is picked, or null.
    public static int[] OptionButton(string text) {
        IntPtr box = FindWindowExW(IntPtr.Zero, IntPtr.Zero, "#32770", "Folder Options");
        if (box == IntPtr.Zero) return null;
        IntPtr button = FindWindowExW(box, IntPtr.Zero, "Button", text);
        IntPtr page = IntPtr.Zero;
        while (button == IntPtr.Zero && (page = FindWindowExW(box, page, "#32770", null)) != IntPtr.Zero)
            button = FindWindowExW(page, IntPtr.Zero, "Button", text);
        if (button == IntPtr.Zero) return null;
        RECT rect;
        GetWindowRect(button, out rect);
        return new int[] { (rect.Left + rect.Right) / 2, (rect.Top + rect.Bottom) / 2, IsWindowEnabled(button) ? 1 : 0,
            (int)SendMessageW(button, 0x00F0 /* BM_GETCHECK */, IntPtr.Zero, IntPtr.Zero) };
    }
    [DllImport("user32.dll")] static extern bool IsWindowEnabled(IntPtr window);

    public static bool HasStatusBar(IntPtr main) {
        return IsWindowVisible(FindWindowExW(main, IntPtr.Zero, "msctls_statusbar32", null));
    }

    // The middle of a button of the lower toolbar, counted from 1 with the separators, or null.
    public static int[] Button(IntPtr main, int place) {
        IntPtr bar = IntPtr.Zero;
        while ((bar = FindWindowExW(main, bar, "ToolbarWindow32", null)) != IntPtr.Zero) {
            Guid kind = typeof(IAccessible).GUID;
            IAccessible all;
            if (AccessibleObjectFromWindow(bar, 0xFFFFFFFC, ref kind, out all) != 0) continue;
            // The upper one, with Back and Forward, has only a few.
            if (all.accChildCount < 10) continue;
            int left, top, width, height;
            all.accLocation(out left, out top, out width, out height, place);
            return new int[] { left + width / 2, top + height / 2 };
        }
        return null;
    }

    // The middle of the button at the end of the search box, which is the last edit box across.
    public static int[] SearchButton(IntPtr main) {
        RECT last = new RECT();
        IntPtr box = IntPtr.Zero;
        while ((box = FindWindowExW(main, box, "Edit", null)) != IntPtr.Zero) {
            RECT rect;
            GetWindowRect(box, out rect);
            if (rect.Right > last.Right) last = rect;
        }
        return new int[] { last.Right + 15, (last.Top + last.Bottom) / 2 };
    }

    // The items of the menus that are open, submenus too.
    public static Part[] MenuItems() {
        List<Part> parts = new List<Part>();
        EnumWindows(delegate(IntPtr window, IntPtr data) {
            StringBuilder name = new StringBuilder(32);
            GetClassNameW(window, name, name.Capacity);
            if (name.ToString() == "#32768" && IsWindowVisible(window)) AddParts(window, parts);
            return true;
        }, IntPtr.Zero);
        return parts.ToArray();
    }

    [StructLayout(LayoutKind.Sequential)] struct MENUITEMINFO {
        public int Size, Mask, Type, State, Id;
        public IntPtr Submenu, Checked, Unchecked, Data, Text;
        public int Length;
        public IntPtr Bitmap;
    }
    [DllImport("user32.dll")] static extern int GetMenuItemCount(IntPtr menu);
    [DllImport("user32.dll")]
    static extern bool GetMenuItemInfoW(IntPtr menu, int item, bool byPosition, ref MENUITEMINFO info);

    // How many items of the open menu have an icon, and how many don't, without the separators.
    public static int[] MenuIcons() {
        int with = 0, without = 0;
        IntPtr window = FindWindowExW(IntPtr.Zero, IntPtr.Zero, "#32768", null);
        IntPtr menu = SendMessageW(window, 0x01E1 /* MN_GETHMENU */, IntPtr.Zero, IntPtr.Zero);
        for (int i = 0; i < GetMenuItemCount(menu); i++) {
            MENUITEMINFO info = new MENUITEMINFO();
            info.Size = Marshal.SizeOf(info);
            info.Mask = 0x100 | 0x80; // MIIM_FTYPE, MIIM_BITMAP
            if (!GetMenuItemInfoW(menu, i, true, ref info)) { without++; continue; }
            if ((info.Type & 0x800) != 0) continue; // MFT_SEPARATOR
            if (info.Bitmap != IntPtr.Zero) with++; else without++;
        }
        return new int[] { with, without };
    }

    // The middle of the Name heading of the list.
    public static int[] Heading(IntPtr main) {
        RECT rect;
        GetWindowRect(List(main), out rect);
        return new int[] { rect.Left + 60, rect.Top + 12 };
    }

    // The arrow after the drive in the address bar, for a folder in it at 100% scaling.
    public static int[] DriveArrow(IntPtr main) {
        RECT rect;
        GetWindowRect(main, out rect);
        return new int[] { rect.Left + 246, rect.Top + 51 };
    }

    // How many trees the window has: the navigation pane is one, so that it scrolls as one.
    public static int Trees(IntPtr main) {
        int count = 0;
        IntPtr tree = IntPtr.Zero;
        while ((tree = FindWindowExW(main, tree, "SysTreeView32", null)) != IntPtr.Zero) count++;
        return count;
    }

    // Scrolls the navigation pane all the way up or down.
    public static void ScrollTree(IntPtr main, bool down) {
        IntPtr tree = FindWindowExW(main, IntPtr.Zero, "SysTreeView32", null);
        SendMessageW(tree, 0x0115 /* WM_VSCROLL */, (IntPtr)(down ? 7 : 6), IntPtr.Zero);
    }

    // The outermost row of the navigation pane with this name, scrolled into sight.
    public static int[] RootRow(IntPtr main, string name) {
        IntPtr tree = FindWindowExW(main, IntPtr.Zero, "SysTreeView32", null);
        IntPtr item = SendMessageW(tree, 0x110A /* TVM_GETNEXTITEM */, IntPtr.Zero, IntPtr.Zero);
        for (; item != IntPtr.Zero; item = SendMessageW(tree, 0x110A, (IntPtr)1 /* TVGN_NEXT */, item)) {
            List<Part> row = new List<Part>();
            int id = (int)SendMessageW(tree, 0x112B /* TVM_MAPHTREEITEMTOACCID */, item, IntPtr.Zero);
            AddPart(Accessible(tree), id, row);
            if (row.Count == 0 || row[0].Name != name) continue;
            SendMessageW(tree, 0x1114 /* TVM_ENSUREVISIBLE */, IntPtr.Zero, item);
            row.Clear();
            AddPart(Accessible(tree), id, row);
            RECT rect;
            GetWindowRect(tree, out rect);
            return new int[] { rect.Left + 60, row[0].Top + row[0].Height / 2 };
        }
        return null;
    }

    // Whether a row of the navigation pane can be seen.
    public static bool InSight(IntPtr main, Part row) {
        RECT rect;
        GetWindowRect(FindWindowExW(main, IntPtr.Zero, "SysTreeView32", null), out rect);
        return row.Top >= rect.Top && row.Top + row.Height <= rect.Bottom;
    }

    // Scrolls a row of the navigation pane into sight, if there is one with this name.
    public static void ShowRow(IntPtr main, string name) {
        IntPtr tree = FindWindowExW(main, IntPtr.Zero, "SysTreeView32", null);
        ShowRow(tree, Accessible(tree), SendMessageW(tree, 0x110A, IntPtr.Zero, IntPtr.Zero), name);
    }

    // The same for the list in the Options dialog.
    public static void ShowOption(string name) {
        IntPtr box = FindWindowExW(IntPtr.Zero, IntPtr.Zero, "#32770", "Folder Options");
        IntPtr page = IntPtr.Zero;
        while (box != IntPtr.Zero && (page = FindWindowExW(box, page, "#32770", null)) != IntPtr.Zero) {
            IntPtr list = FindWindowExW(page, IntPtr.Zero, "SysTreeView32", null);
            if (list != IntPtr.Zero && IsWindowVisible(list))
                ShowRow(list, Accessible(list), SendMessageW(list, 0x110A, IntPtr.Zero, IntPtr.Zero), name);
        }
    }

    static bool ShowRow(IntPtr tree, IAccessible all, IntPtr item, string name) {
        for (; item != IntPtr.Zero; item = SendMessageW(tree, 0x110A, (IntPtr)1, item)) {
            List<Part> row = new List<Part>();
            AddPart(all, (int)SendMessageW(tree, 0x112B, item, IntPtr.Zero), row);
            if (row.Count > 0 && string.Equals(row[0].Name, name, StringComparison.OrdinalIgnoreCase)) {
                SendMessageW(tree, 0x1114, IntPtr.Zero, item);
                return true;
            }
            if (ShowRow(tree, all, SendMessageW(tree, 0x110A, (IntPtr)4, item), name)) return true;
        }
        return false;
    }

    // A place near the bottom right of the list, where a short folder has nothing.
    public static int[] EmptySpace(IntPtr main) {
        RECT rect;
        GetWindowRect(List(main), out rect);
        return new int[] { rect.Right - 150, rect.Bottom - 60 };
    }

    // What screen readers say of a row besides its name: the text of its other columns.
    public static string Describe(IntPtr main, string name) {
        Guid kind = typeof(IAccessible).GUID;
        IAccessible all;
        if (AccessibleObjectFromWindow(List(main), 0xFFFFFFFC, ref kind, out all) != 0) return null;
        for (int child = 1; child <= all.accChildCount; child++) {
            try {
                if (all.get_accName(child) == name) return all.get_accDescription(child);
            } catch (Exception) { }
        }
        return null;
    }

    // How many groups the list shows, or 0 if it isn't grouped.
    public static int Groups(IntPtr main) {
        IntPtr list = List(main);
        if (SendMessageW(list, 0x1000 + 175, IntPtr.Zero, IntPtr.Zero) == IntPtr.Zero) return 0; // LVM_ISGROUPVIEWENABLED
        return (int)SendMessageW(list, 0x1000 + 152, IntPtr.Zero, IntPtr.Zero); // LVM_GETGROUPCOUNT
    }
}
'@

# Makes a folder that Windows takes for a cloud's, as OneDrive does with its own. No program looks
# after it, so nothing is ever uploaded or downloaded.
Add-Type -TypeDefinition @'
using System;
using System.ComponentModel;
using System.Runtime.InteropServices;

public static class PretendCloud {
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)] struct Registration {
        public int Size;
        public string Name, Version;
        public IntPtr Identity;
        public int IdentityLength;
        public IntPtr FileIdentity;
        public int FileIdentityLength;
        public Guid Id;
    }
    [StructLayout(LayoutKind.Sequential)] struct Policies {
        public int Size;
        public ushort Hydration, HydrationModifier, Population, PopulationModifier;
        public int InSync, HardLinks, Management;
    }
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)] struct Placeholder {
        public string Name;
        public long Created, Accessed, Written, Changed;
        public uint Attributes;
        public long Length;
        public IntPtr Identity;
        public int IdentityLength, Flags, Result;
        public long Usn;
    }
    [DllImport("cldapi.dll", CharSet = CharSet.Unicode, PreserveSig = false)]
    static extern void CfRegisterSyncRoot(string path, ref Registration registration, ref Policies policies, int flags);
    [DllImport("cldapi.dll", CharSet = CharSet.Unicode, PreserveSig = false)]
    static extern void CfUnregisterSyncRoot(string path);
    [DllImport("cldapi.dll", CharSet = CharSet.Unicode, PreserveSig = false)]
    static extern void CfCreatePlaceholders(string folder, [In, Out] Placeholder[] items, int count, int flags, out int made);
    [DllImport("cldapi.dll", PreserveSig = false)]
    static extern void CfConvertToPlaceholder(IntPtr file, byte[] identity, int length, int flags, IntPtr usn, IntPtr overlapped);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern IntPtr CreateFileW(string path, uint access, uint share, IntPtr security, uint how, uint flags, IntPtr template);
    [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr handle);

    public static void Register(string folder) {
        Registration registration = new Registration();
        registration.Size = Marshal.SizeOf(registration);
        registration.Name = "Pretend Cloud";
        registration.Version = "1";
        registration.Id = new Guid("7f0c3a52-31c5-4f43-8a4e-5b7d1c0f9e21");
        Policies policies = new Policies();
        policies.Size = Marshal.SizeOf(policies);
        policies.Hydration = 2;  // CF_HYDRATION_POLICY_FULL
        policies.Population = 3; // CF_POPULATION_POLICY_ALWAYS_FULL
        CfRegisterSyncRoot(folder, ref registration, ref policies, 0);
    }
    public static void Unregister(string folder) { CfUnregisterSyncRoot(folder); }

    // A file that is online only.
    public static void AddOnline(string folder, string name) {
        IntPtr identity = Marshal.StringToHGlobalUni(name);
        long now = DateTime.Now.ToFileTime();
        Placeholder[] items = { new Placeholder {
            Name = name, Created = now, Accessed = now, Written = now, Changed = now,
            Attributes = 0x20, Length = 5000, Identity = identity, IdentityLength = 2 * name.Length,
            Flags = 2 /* CF_PLACEHOLDER_CREATE_FLAG_MARK_IN_SYNC */ } };
        int made;
        CfCreatePlaceholders(folder, items, 1, 0, out made);
        Marshal.FreeHGlobal(identity);
    }

    // Has the cloud take in a file or folder that is there, as if it had been uploaded.
    public static void TakeIn(string path) {
        IntPtr file = CreateFileW(path, 0x40000000, 7, IntPtr.Zero, 3, 0x02000000, IntPtr.Zero);
        if (file == (IntPtr)(-1)) throw new Win32Exception();
        try {
            CfConvertToPlaceholder(file, new byte[] { 1 }, 1, 1 /* CF_CONVERT_FLAG_MARK_IN_SYNC */, IntPtr.Zero, IntPtr.Zero);
        } finally { CloseHandle(file); }
    }
}
'@

$script:passed = 0
$script:failed = 0
$script:report = @()
New-Item -ItemType Directory -Force $Shots | Out-Null
$Shots = (Resolve-Path $Shots).Path
$Exe = (Resolve-Path $Exe).Path

function Save-Screen([string] $name) {
    $area = [System.Windows.Forms.SystemInformation]::VirtualScreen
    $picture = New-Object System.Drawing.Bitmap $area.Width, $area.Height
    $canvas = [System.Drawing.Graphics]::FromImage($picture)
    $canvas.CopyFromScreen($area.Location, [System.Drawing.Point]::Empty, $area.Size)
    $file = Join-Path $Shots "$name.png"
    $picture.Save($file)
    if ($LogShots) {
        Write-Host "SHOT $name $([Convert]::ToBase64String([System.IO.File]::ReadAllBytes($file)))"
    }
    $canvas.Dispose()
    $picture.Dispose()
}

# Waits up to $seconds for the condition to hold.
function Wait-For([scriptblock] $condition, [int] $seconds = 8) {
    $end = (Get-Date).AddSeconds($seconds)
    do {
        if (& $condition) { return $true }
        Start-Sleep -Milliseconds 200
    } while ((Get-Date) -lt $end)
    return $false
}

# Adds a row to the table on the run's summary page.
function Add-Result([string] $result, [string] $what) {
    $script:report += "| $result | $($what -replace '\s+', ' ' -replace '\|', '\|') |"
}

function Check([string] $what, [scriptblock] $condition) {
    if (Wait-For $condition) {
        Write-Host "PASS  $what"
        $script:passed++
        Add-Result ':white_check_mark: Passed' $what
    } else {
        Write-Host "FAIL  $what"
        $script:failed++
        Add-Result ':x: Failed' $what
        Save-Screen ('fail-' + ($what -replace '\W+', '-'))
    }
}

function Find-Item([string] $name) {
    [Native]::Rows($app.MainWindowHandle) | Where-Object Name -eq $name | Select-Object -First 1
}

function Click-At([int] $x, [int] $y, [switch] $Right) {
    $down, $up = if ($Right) { 8, 16 } else { 2, 4 }
    [Native]::SetCursorPos($x, $y) | Out-Null
    Start-Sleep -Milliseconds 100
    [Native]::mouse_event($down, 0, 0, 0, [UIntPtr]::Zero)
    [Native]::mouse_event($up, 0, 0, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 700
}

function Find-InTree([string] $name) {
    [Native]::TreeRows($app.MainWindowHandle) | Where-Object Name -eq $name | Select-Object -First 1
}

function Click-InTree([string] $name, [switch] $Right) {
    if (-not (Wait-For { Find-InTree $name })) {
        Save-Screen 'missing-in-tree'
        throw "$name is not in the tree, only: $([Native]::TreeRows($app.MainWindowHandle).Name -join ', ')"
    }
    [Native]::ShowRow($app.MainWindowHandle, $name)
    Start-Sleep -Milliseconds 300
    $row = Find-InTree $name
    Click-At ($row.Left + $row.Width / 2) ($row.Top + $row.Height / 2) -Right:$Right
}

function Click-Item([string] $name, [switch] $Right) {
    if (-not (Wait-For { Find-Item $name })) {
        Save-Screen 'missing-row'
        throw "$name is not in the list"
    }
    $row = Find-Item $name
    Click-At ($row.Left + 40) ($row.Top + $row.Height / 2) -Right:$Right
}

# Drags one item in the list onto another, with the rest of what is selected.
# Points at an item, and waits for as long as it takes to select it that way.
function Point-Item([string] $name) {
    $row = Find-Item $name
    [Native]::SetCursorPos($row.Left + 40, $row.Top + $row.Height / 2) | Out-Null
    [Native]::mouse_event(1, 1, 0, 0, [UIntPtr]::Zero) # a move, which windows notice
    Start-Sleep 2
}

function Drag-Item([string] $name, [string] $onto) {
    $from, $to = (Find-Item $name), (Find-Item $onto)
    $x, $y = ($from.Left + 40), ($from.Top + $from.Height / 2)
    $dx, $dy = ($to.Left + 40 - $x), ($to.Top + $to.Height / 2 - $y)
    [Native]::SetCursorPos($x, $y) | Out-Null
    Start-Sleep -Milliseconds 100
    [Native]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero)
    foreach ($step in 1..10) {
        Start-Sleep -Milliseconds 100
        [Native]::SetCursorPos($x + $dx * $step / 10, $y + $dy * $step / 10) | Out-Null
    }
    Start-Sleep -Milliseconds 300
    Save-Screen '13-dragging-results'
    [Native]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 700
}

# The app draws the words on these buttons itself, so they are found by their place.
$places = @{ 'New' = 1; 'Sort' = 9; 'View' = 10; 'Search options' = 12; 'Close search' = 13; 'See more' = 15 }
function Click-Button([string] $name) {
    $x, $y = [Native]::Button($app.MainWindowHandle, $places[$name])
    Click-At $x $y
}

# The magnifying glass or cross at the end of the search box.
function Click-SearchButton {
    $x, $y = [Native]::SearchButton($app.MainWindowHandle)
    Click-At $x $y
}

# A submenu comes before the menu it is on, which can have an item of the same name.
function Find-MenuItem([string] $name) {
    [Native]::MenuItems() | Where-Object Name -eq $name | Select-Object -First 1
}

# Clicks an item of an open menu, or opens its submenu.
function Click-Menu([string] $name) {
    if (-not (Wait-For { Find-MenuItem $name } 4)) {
        Save-Screen 'missing-menu-item'
        throw "No $name on the menu, only: $([Native]::MenuItems().Name -join ', ')"
    }
    $item = Find-MenuItem $name
    Click-At ($item.Left + $item.Width / 2) ($item.Top + $item.Height / 2)
}

# Checks that the items of the open menu and submenu are as tall as those of all the others,
# and takes a picture.
$script:itemHeight = 0
function Check-MenuSpacing([string] $what) {
    Check "the items are spaced alike on the menu of $what" {
        $heights = @([Native]::MenuItems().Height | Sort-Object -Unique)
        if ($heights.Count -gt 0 -and -not $script:itemHeight) { $script:itemHeight = $heights[0] }
        $heights.Count -eq 1 -and $heights[0] -eq $script:itemHeight
    }
    Write-Host "      heights: $([Native]::MenuItems().Height -join ', ')"
    Save-Screen "16-spacing-of-$($what -replace '\W+', '-')"
}

# Checks the right-click menu that is open, and takes its picture.
function Check-MenuIcons([string] $what) {
    Check "every item has an icon on the menu of $what" {
        $with, $without = [Native]::MenuIcons()
        $with -gt 0 -and $without -eq 0
    }
    Write-Host "      $(([Native]::MenuItems() | ForEach-Object { "$($_.Name) [$($_.Shortcut)]" }) -join ', ')"
    Save-Screen "15-menu-of-$($what -replace '\W+', '-')"
}

function Group-By([string] $column) {
    Click-Button 'Sort'
    Click-Menu 'Group by'
    Click-Menu $column
}

# File Explorer's own settings, which the app shares.
$explorerKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer'
function Get-Setting([string] $name, [string] $key = 'Advanced') {
    (Get-ItemProperty "$explorerKey\$key" -ErrorAction SilentlyContinue).$name
}
function Set-Setting([string] $name, $value, [string] $key = 'Advanced') {
    if ($null -eq $value) {
        Remove-ItemProperty "$explorerKey\$key" $name -ErrorAction SilentlyContinue
    } else {
        # A new user doesn't have them all yet.
        if (-not (Test-Path "$explorerKey\$key")) { New-Item "$explorerKey\$key" | Out-Null }
        Set-ItemProperty "$explorerKey\$key" $name $value -Type DWord
    }
}

# Opens Folder Options at a tab.
function Open-Options([string] $tab) {
    Click-Button 'See more'
    Click-Menu 'Options'
    if (-not (Wait-For { [Native]::OptionTabs() | Where-Object Name -eq $tab })) {
        Save-Screen 'missing-tab'
        throw "No $tab tab in Folder Options, only: $([Native]::OptionTabs().Name -join ', ')"
    }
    $place = [Native]::OptionTabs() | Where-Object Name -eq $tab
    Click-At ($place.Left + $place.Width / 2) ($place.Top + $place.Height / 2)
}

function Click-OptionButton([string] $text) {
    if (-not (Wait-For { [Native]::OptionButton($text) })) {
        Save-Screen 'missing-option-button'
        throw "No $text in Folder Options"
    }
    $place = [Native]::OptionButton($text)
    Click-At $place[0] $place[1]
}

# Clicks items of the list on the View tab.
function Click-Options([string[]] $names) {
    foreach ($name in $names) {
        if (-not (Wait-For { [Native]::OptionRows() | Where-Object Name -eq $name })) {
            Save-Screen 'missing-option'
            throw "No $name in Options, only: $([Native]::OptionRows().Name -join ', ')"
        }
        [Native]::ShowOption($name)
        Start-Sleep -Milliseconds 200
        $row = [Native]::OptionRows() | Where-Object Name -eq $name
        Click-At ($row.Left + $row.Width / 2) ($row.Top + $row.Height / 2)
    }
}

# Opens Options, clicks items of its list, and then OK.
function Pick-Options([string[]] $names, [string] $shot) {
    Open-Options 'View'
    Click-Options $names
    if ($shot) { Save-Screen $shot }
    Send-Keys '{ENTER}'
}

# Whether the test picture, which is all orange red, is seen in the large icons view.
function Test-Thumbnail {
    $item = Find-Item 'picture.png'
    if (-not $item) { return $false }
    $dot = New-Object System.Drawing.Bitmap 1, 1
    $canvas = [System.Drawing.Graphics]::FromImage($dot)
    $canvas.CopyFromScreen($item.Left + $item.Width / 2, $item.Top + 50, 0, 0, $dot.Size)
    $color = $dot.GetPixel(0, 0)
    $color.R -gt 200 -and $color.G -lt 120 -and $color.B -lt 60
}

# The names shown in the File Explorer window that is open.
function Get-ExplorerNames {
    $all = [System.Windows.Automation.Condition]::TrueCondition
    $class = New-Object System.Windows.Automation.PropertyCondition (
        [System.Windows.Automation.AutomationElement]::ClassNameProperty), 'CabinetWClass'
    $window = [System.Windows.Automation.AutomationElement]::RootElement.FindFirst('Children', $class)
    if (-not $window) { return }
    $window.Current.Name
    $window.FindAll('Descendants', $all) |
        Where-Object { $_.Current.ClassName -eq 'UIItem' } | ForEach-Object { $_.Current.Name }
}

function Send-Keys([string] $keys) {
    [System.Windows.Forms.SendKeys]::SendWait($keys)
    Start-Sleep -Milliseconds 700
}

# The taskbar, and the list that a right-click on it opened. That list isn't among the desktop's
# windows, but it has the focus, so it is found from there.
function Get-ShellParts {
    $desktop = [System.Windows.Automation.AutomationElement]::RootElement
    $all = [System.Windows.Automation.Condition]::TrueCondition
    $windows = @($desktop.FindAll('Children', $all) | Where-Object { $_.Current.ClassName -eq 'Shell_TrayWnd' })
    try {
        $window = [System.Windows.Automation.AutomationElement]::FocusedElement
        while ($window -and $window.Current.ProcessId -ne $app.Id) {
            $parent = [System.Windows.Automation.TreeWalker]::RawViewWalker.GetParent($window)
            if (-not $parent -or $parent -eq $desktop) {
                $windows += $window
                break
            }
            $window = $parent
        }
    } catch { } # It closed meanwhile.
    $windows | ForEach-Object { $_.FindAll('Descendants', $all) }
}

function Find-InShell([string] $name) {
    Get-ShellParts |
        Where-Object { $_.Current.Name -like $name -and $_.Current.BoundingRectangle.Width -gt 0 } |
        Select-Object -First 1
}

function Click-InShell([string] $name, [switch] $Right) {
    if (-not (Wait-For { Find-InShell $name })) {
        Save-Screen 'missing-in-shell'
        throw "$name is not on the taskbar or its list, only: $((Get-ShellParts).Current.Name -join ', ')"
    }
    $box = (Find-InShell $name).Current.BoundingRectangle
    Click-At ($box.Left + $box.Width / 2) ($box.Top + $box.Height / 2) -Right:$Right
}

$os = Get-CimInstance Win32_OperatingSystem
$screen = [System.Windows.Forms.SystemInformation]::VirtualScreen
Write-Host "$($os.Caption) $($os.Version), screen $($screen.Width)x$($screen.Height)"

$folder = Join-Path $env:SystemDrive "\rsfe-test-$PID"
New-Item -ItemType Directory "$folder\Alpha\Inner" | Out-Null
Set-Content "$folder\one.txt" 'one'
Set-Content "$folder\two.txt" 'two'
$picture = New-Object System.Drawing.Bitmap 300, 200
[System.Drawing.Graphics]::FromImage($picture).Clear([System.Drawing.Color]::OrangeRed)
$picture.Save("$folder\picture.png")
$picture.Dispose()

# The names of files are looked for with their extensions.
$settings = 'Hidden', 'ShowSuperHidden', 'HideFileExt', 'HideDrivesWithNoMedia', 'IconsOnly',
    'ShowEncryptCompressedColor', 'UseCompactMode', 'ShowStatusBar', 'NavPaneShowAllCloudStates'
$before = @{}
foreach ($name in $settings) { $before[$name] = Get-Setting $name }
$fullPathBefore = Get-Setting 'FullPath' 'CabinetState'
foreach ($name in $settings) { Set-Setting $name $null }
Set-Setting 'FullPath' $null 'CabinetState'
Set-Setting 'HideFileExt' 0
# Windows Server shows no thumbnails unless it is told to.
Set-Setting 'IconsOnly' 0

# The Linux distributions, as WSL keeps them, and one that is made to look installed. While that
# is there, WSL itself may fail, as the rest of what it keeps is missing.
$linuxKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Lxss'
$fakeLinux = "$linuxKey\{00000000-0000-0000-0000-0000$('{0:x8}' -f $PID)}"
$hadLinuxKey = Test-Path $linuxKey

# What a cloud's program puts in the registry to be in Explorer's navigation pane, and for Explorer
# to show the status of its files.
$cloud = Join-Path $env:SystemDrive "\OneDrive - rsfe-$PID"
$cloudClass = '{5b1de9b6-6a0a-4c0e-9d0c-2f6a3c1b7e44}'
$cloudKey = "HKCU:\Software\Classes\CLSID\$cloudClass"
$cloudPlace = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\Desktop\NameSpace\$cloudClass"
$sid = [System.Security.Principal.WindowsIdentity]::GetCurrent().User.Value
$cloudRoot = "HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\SyncRootManager\PretendCloud!$sid!Test"
function Add-Cloud {
    New-Item -ItemType Directory "$cloud\Papers\Old" -Force | Out-Null
    [PretendCloud]::Register($cloud)
    Set-Content "$cloud\here.txt" 'here'
    Set-Content "$cloud\Papers\paper.txt" 'paper'
    # A folder with an icon of its own: a red cross.
    New-Item -ItemType Directory "$cloud\Shapes" -Force | Out-Null
    Set-Content "$cloud\Shapes\desktop.ini" "[.ShellClassInfo]`r`nIconResource=%SystemRoot%\system32\shell32.dll,131"
    foreach ($item in 'here.txt', 'Papers\paper.txt', 'Papers\Old', 'Papers', 'Shapes\desktop.ini', 'Shapes') { [PretendCloud]::TakeIn("$cloud\$item") }
    attrib +s +h "$cloud\Shapes\desktop.ini"
    attrib +r "$cloud\Shapes"
    [PretendCloud]::AddOnline($cloud, 'online.txt')
    [PretendCloud]::AddOnline($cloud, 'program.exe')

    New-Item "$cloudRoot\UserSyncRoots" -Force | Out-Null
    Set-ItemProperty "$cloudRoot\UserSyncRoots" $sid $cloud
    Set-ItemProperty $cloudRoot 'DisplayNameResource' 'Pretend Cloud'
    Set-ItemProperty $cloudRoot 'IconResource' '%SystemRoot%\system32\imageres.dll,-1043' -Type ExpandString
    Set-ItemProperty $cloudRoot 'Flags' 34 -Type DWord

    New-Item "$cloudKey\Instance\InitPropertyBag", "$cloudKey\DefaultIcon", "$cloudKey\InProcServer32", "$cloudKey\ShellFolder", $cloudPlace -Force | Out-Null
    Set-Item $cloudKey 'Pretend Cloud'
    Set-ItemProperty $cloudKey 'System.IsPinnedToNameSpaceTree' 1 -Type DWord
    Set-ItemProperty $cloudKey 'SortOrderIndex' 0x42 -Type DWord
    Set-ItemProperty "$cloudKey\DefaultIcon" '(default)' '%SystemRoot%\system32\imageres.dll,-1043' -Type ExpandString
    Set-ItemProperty "$cloudKey\InProcServer32" '(default)' '%SystemRoot%\system32\shell32.dll' -Type ExpandString
    Set-ItemProperty "$cloudKey\Instance" 'CLSID' '{0E5AAE11-A475-4c5b-AB00-C66DE400274E}'
    Set-ItemProperty "$cloudKey\Instance\InitPropertyBag" 'Attributes' 0x11 -Type DWord
    Set-ItemProperty "$cloudKey\Instance\InitPropertyBag" 'TargetFolderPath' $cloud -Type ExpandString
    Set-ItemProperty "$cloudKey\ShellFolder" 'FolderValueFlags' 0x28 -Type DWord
    Set-ItemProperty "$cloudKey\ShellFolder" 'Attributes' ([BitConverter]::ToInt32([BitConverter]::GetBytes(0xF080004DL), 0)) -Type DWord
    Set-Item $cloudPlace 'Pretend Cloud'
}
function Remove-Cloud {
    Remove-Item -Recurse $cloudPlace, $cloudKey, $cloudRoot -ErrorAction SilentlyContinue
    if (Test-Path $cloud) {
        try { [PretendCloud]::Unregister($cloud) } catch { Write-Host "$_" }
        Remove-Item -Recurse -Force $cloud -ErrorAction SilentlyContinue
    }
}
function Get-Status([string] $name) { "$([Native]::Describe($app.MainWindowHandle, $name))" }
function Get-CloudAttributes([string] $name) { [int][System.IO.File]::GetAttributes("$cloud\$name") }

$app = $null
try {
    # What it says if it panics is kept, to be shown if it stops by itself.
    $complaints = [System.IO.Path]::GetTempFileName()
    $app = Start-Process $Exe -ArgumentList $folder -PassThru -RedirectStandardError $complaints
    $null = $app.Handle # without this, its exit code can't be read later
    Check 'the window opens' { $app.Refresh(); $app.MainWindowHandle -ne 0 }
    [Native]::SetForegroundWindow($app.MainWindowHandle) | Out-Null
    Check 'the folder is listed' { (Find-Item 'one.txt') -and (Find-Item 'Alpha') }
    Start-Sleep 2
    Save-Screen '1-start'

    Click-Button 'See more'
    Save-Screen 'about-menu'
    Send-Keys 'b'
    $version = (Get-Item $Exe).VersionInfo.ProductVersion
    Check 'About shows the version' {
        "$([Native]::MessageText('About RS File Explorer'))".EndsWith("Version $version")
    }
    Save-Screen 'about'
    Send-Keys '{ENTER}'
    Check 'About closes' { $null -eq [Native]::MessageText('About RS File Explorer') }

    Click-Item 'one.txt'
    Send-Keys '^c'
    Send-Keys '^v'
    Check 'copy and paste' { Test-Path "$folder\one - Copy.txt" }

    Click-Item 'two.txt'
    Send-Keys '{F2}'
    Send-Keys '^a'
    Send-Keys 'three.txt{ENTER}'
    Check 'rename' { (Test-Path "$folder\three.txt") -and -not (Test-Path "$folder\two.txt") }
    Send-Keys '^z'
    Check 'undo a rename' { Test-Path "$folder\two.txt" }

    # AltGr+E, which types a letter on many keyboards, is Ctrl+Alt+E to Windows.
    Click-Item 'two.txt'
    Send-Keys '{F2}'
    Send-Keys '^%e'
    Send-Keys '^a'
    Send-Keys 'altgr.txt{ENTER}'
    Check 'AltGr+E while renaming is not Ctrl+E' {
        (Test-Path "$folder\altgr.txt") -and -not (Test-Path "$folder\two.txt")
    }
    Send-Keys '^z'
    Check 'undo that rename' { Test-Path "$folder\two.txt" }

    Set-Content "$folder\outside.txt" 'made by another program'
    Check 'a file made elsewhere appears' { Find-Item 'outside.txt' }

    Click-Item 'two.txt'
    Send-Keys '{DELETE}'
    if (-not (Wait-For { -not (Test-Path "$folder\two.txt") } 3)) {
        Save-Screen '2-delete-question'
        Send-Keys '{ENTER}'
    }
    Check 'delete' { -not (Test-Path "$folder\two.txt") }
    Send-Keys '^z'
    Check 'undo a delete' { Test-Path "$folder\two.txt" }

    Click-Item 'Alpha'
    Send-Keys '+{F10}'
    Save-Screen '3-right-click-menu'
    Send-Keys '{ESC}'

    Send-Keys '^+2'
    Check 'photos have thumbnails' { Test-Thumbnail }
    Save-Screen '4-large-icons'
    Send-Keys '^+6'

    # New, from the toolbar, the keyboard and the right-click menu.
    Click-Button 'New'
    Save-Screen '6-new-menu'
    Click-Menu 'Folder'
    Check 'New makes a folder' { Test-Path "$folder\New folder" }
    Send-Keys 'Made{ENTER}'
    Check 'New lets it be named' { (Test-Path "$folder\Made") -and -not (Test-Path "$folder\New folder") }
    Send-Keys '^z'
    Send-Keys '^z'
    Check 'undo New' { -not (Test-Path "$folder\Made") -and -not (Test-Path "$folder\New folder") }
    Send-Keys '^+n'
    Check 'Ctrl+Shift+N makes a folder' { Test-Path "$folder\New folder" }
    Send-Keys 'Zulu{ENTER}'
    $x, $y = [Native]::EmptySpace($app.MainWindowHandle)
    Click-At $x $y -Right
    Click-Menu 'New'
    Click-Menu 'Text Document'
    Check 'New makes a text document' { Test-Path "$folder\New Text Document.txt" }
    Send-Keys 'notes{ENTER}'
    Check 'the document keeps its extension' { Test-Path "$folder\notes.txt" }

    # Open with. A .log file's submenu is made by the app, a .txt file's by Windows.
    Set-Content "$folder\events.log" 'log'
    Set-Content "$folder\tool.exe" ''
    # They move the rows below them, so wait before clicking any.
    Check 'the new files are listed' { (Find-Item 'events.log') -and (Find-Item 'tool.exe') }
    foreach ($name in 'one.txt', 'events.log') {
        Click-Item $name -Right
        Click-Menu 'Open with'
        Check "Open with for $name" { (Find-MenuItem 'Choose another app') -and (Find-MenuItem 'Notepad') }
        Write-Host "      $([Native]::MenuItems().Name -join ', ')"
        Save-Screen "7-open-with-$name"
        Click-Menu 'Notepad'
        Check "Open with opens $name in Notepad" {
            Get-Process notepad -ErrorAction SilentlyContinue | Where-Object MainWindowTitle -like "*$name*"
        }
        Get-Process notepad -ErrorAction SilentlyContinue |
            Where-Object MainWindowTitle -like "*$name*" | Stop-Process
        [Native]::SetForegroundWindow($app.MainWindowHandle) | Out-Null
        Start-Sleep -Milliseconds 500
    }
    Click-Item 'tool.exe' -Right
    Check 'programs have no Open with' {
        (Find-MenuItem 'Properties') -and -not ([Native]::MenuItems() | Where-Object Name -like 'Open with*')
    }
    Send-Keys '{ESC}'

    # Run as administrator. This computer's user is one already, and Windows doesn't ask it.
    Set-Content "$folder\script.bat" '@echo ran> "%~dp0ran.log"'
    $shortcut = (New-Object -ComObject WScript.Shell).CreateShortcut("$folder\to-script.lnk")
    $shortcut.TargetPath = "$folder\script.bat"
    $shortcut.Save()
    # A shortcut's extension is never shown.
    Check 'the script and its shortcut are listed' { (Find-Item 'script.bat') -and (Find-Item 'to-script') }
    foreach ($name in 'one.txt', 'Alpha') {
        Click-Item $name -Right
        Check "$name has no Run as administrator" {
            (Find-MenuItem 'Properties') -and -not (Find-MenuItem 'Run as administrator')
        }
        Send-Keys '{ESC}'
    }
    Click-Item 'tool.exe' -Right
    Check 'a program has Run as administrator' { Find-MenuItem 'Run as administrator' }
    Send-Keys '{ESC}'
    foreach ($name in 'script.bat', 'to-script') {
        Click-Item $name -Right
        Save-Screen "7-run-as-administrator-$name"
        Click-Menu 'Run as administrator'
        Check "Run as administrator runs $name" { Test-Path "$folder\ran.log" }
        Start-Sleep 1
        Remove-Item "$folder\ran.log" -ErrorAction SilentlyContinue
        [Native]::SetForegroundWindow($app.MainWindowHandle) | Out-Null
    }
    # The steps below count what is in the folder.
    Remove-Item "$folder\script.bat", "$folder\to-script.lnk"
    Check 'the script and its shortcut are gone' { -not (Find-Item 'script.bat') -and -not (Find-Item 'to-script') }

    # The icons and shortcuts of the right-click menus.
    foreach ($name in 'one.txt', 'picture.png', 'tool.exe', 'Alpha') {
        Click-Item $name -Right
        Check-MenuIcons $name
        if ($name -eq 'one.txt') {
            Check 'the menu shows the shortcuts' {
                $wanted = @{
                    'Open' = 'Enter'; 'Copy as path' = 'Ctrl+Shift+C'; 'Delete' = 'Del'
                    'Rename' = 'F2'; 'Properties' = 'Alt+Enter'
                }
                -not ($wanted.Keys | Where-Object { (Find-MenuItem $_).Shortcut -ne $wanted[$_] })
            }
        }
        Send-Keys '{ESC}'
    }
    $x, $y = [Native]::EmptySpace($app.MainWindowHandle)
    Click-At $x $y -Right
    Check-MenuIcons 'empty space'
    Send-Keys '{ESC}'
    Send-Keys '%{UP}'
    Send-Keys '%{UP}'
    Check 'up to This PC' { $app.Refresh(); $app.MainWindowTitle -like 'This PC*' }
    Click-Item ([Native]::Rows($app.MainWindowHandle)[0].Name) -Right
    Check-MenuIcons 'a drive'
    Send-Keys '{ESC}'
    foreach ($place in 'This PC', 'Home', 'Quick access') {
        $x, $y = [Native]::RootRow($app.MainWindowHandle, $(if ($place -eq 'This PC') { $place } else { 'Home' }))
        if ($place -eq 'Quick access') { $y += 64 } # the link under Home and the line
        Click-At $x $y -Right
        Check-MenuIcons $place
        Send-Keys '{ESC}'
    }
    Send-Keys '%{LEFT}'
    Send-Keys '%{LEFT}'
    Check 'back in the folder' { Find-Item 'one.txt' }

    # Linux, first with a real distribution if there is one that Windows itself can read.
    $realLinux = '\\wsl.localhost\rsfe-linux'
    $installed = Get-ChildItem $linuxKey -ErrorAction SilentlyContinue |
        Where-Object { $_.GetValue('DistributionName') -eq 'rsfe-linux' }
    $why = 'none is installed'
    if ($installed) {
        try { Get-ChildItem $realLinux -ErrorAction Stop | Out-Null; $why = '' } catch { $why = "$_" }
    }
    if (-not $why) {
        Send-Keys '^l'
        Send-Keys '\\wsl.localhost{ENTER}'
        Check 'Linux lists the real distribution' { Find-Item 'rsfe-linux' }
        Click-InTree 'Linux'
        Send-Keys '{RIGHT}'
        Click-InTree 'rsfe-linux'
        Check 'the files of a distribution are listed' { (Find-Item 'etc') -and (Find-Item 'home') }
        Save-Screen '20-linux-files'
        Click-Item 'home'
        Send-Keys '{ENTER}'
        Check 'a Linux folder opens' { $app.Refresh(); $app.MainWindowTitle -like 'home -*' }
        Send-Keys '^+n'
        Send-Keys 'made here{ENTER}'
        Check 'a folder can be made in Linux' { Test-Path "$realLinux\home\made here" }
        Send-Keys '^l'
        Send-Keys '/etc{ENTER}'
        Check 'a path typed as in Linux works' { Find-Item 'passwd' }
        Check 'links that lead nowhere in Windows are listed' { Find-Item 'mtab' }
        Save-Screen '20-linux-etc'
        Send-Keys '%{UP}'
        Send-Keys '%{UP}'
        Check 'up from a distribution is Linux' { $app.Refresh(); $app.MainWindowTitle -like 'Linux -*' }
    } else {
        Write-Host "SKIP  the files of a Linux distribution: $why"
        Add-Result ':heavy_minus_sign: Skipped' "the files of a Linux distribution: $why"
    }

    # Then with one that only looks installed.
    New-Item $fakeLinux -Force | Out-Null
    Set-ItemProperty $fakeLinux 'DistributionName' 'Pretend-1.0'
    Set-ItemProperty $fakeLinux 'State' 1 -Type DWord
    Send-Keys '^l'
    Send-Keys '\\wsl.localhost{ENTER}'
    Send-Keys '{F5}'
    Check 'Linux lists a new distribution' {
        $app.Refresh()
        $app.MainWindowTitle -like 'Linux -*' -and (Find-Item 'Pretend-1.0')
    }
    Check 'Linux is in the tree' { Find-InTree 'Linux' }
    Save-Screen '20-linux'
    Click-Item 'Pretend-1.0' -Right
    Check 'a distribution can be opened but not deleted' {
        (Find-MenuItem 'Open') -and -not (Find-MenuItem 'Delete')
    }
    Check-MenuIcons 'a Linux distribution'
    Send-Keys '{ESC}'
    Click-InTree 'Linux' -Right
    Check-MenuIcons 'Linux'
    Send-Keys '{ESC}'
    Send-Keys '^+2'
    Start-Sleep 1
    Save-Screen '20-linux-large-icons'
    Send-Keys '^+6'
    Remove-Item $fakeLinux
    Send-Keys '{F5}'
    Check 'a distribution that was removed goes' { -not (Find-Item 'Pretend-1.0') }
    Send-Keys '^l'
    Send-Keys "$folder{ENTER}"
    Check 'back from Linux' { Find-Item 'one.txt' }

    # OneDrive, for which another cloud stands in, as it needs an account.
    Add-Cloud
    Write-Host "      attributes: $('here.txt', 'online.txt', 'Papers' | ForEach-Object { '{0} 0x{1:x}' -f $_, (Get-CloudAttributes $_) })"
    # This PC, which may be out of sight in the tree.
    Send-Keys '%{UP}'
    Send-Keys '%{UP}'
    Send-Keys '{F5}'
    Check 'a cloud is on the left' { Find-InTree 'Pretend Cloud' }
    Check 'a cloud is between Home and Quick access' {
        $place = (Find-InTree 'Pretend Cloud').Top
        # Not "home", which is in the tree too.
        $homeRow = [Native]::TreeRows($app.MainWindowHandle) | Where-Object Name -ceq 'Home' | Select-Object -First 1
        $place -gt $homeRow.Top -and $place -lt (Find-InTree 'Desktop').Top
    }
    Save-Screen '22-cloud-under-home'
    Click-InTree 'Pretend Cloud'
    Check 'the files of a cloud are listed' { (Find-Item 'here.txt') -and (Find-Item 'online.txt') }
    Check 'an online file is shown as one' { (Get-Status 'online.txt') -like '*Available when online*' }
    Check 'a downloaded file is shown as one' { (Get-Status 'here.txt') -like '*Available on this device*' }
    Write-Host "      $('here.txt', 'online.txt', 'program.exe', 'Papers' | ForEach-Object { "[$_] $(Get-Status $_)" })"
    Save-Screen '22-cloud'
    # The keyboard is in the navigation pane after the click.
    Send-Keys '{RIGHT}'
    Check 'a cloud expands where it is' {
        $root, $row = (Find-InTree 'Pretend Cloud'), (Find-InTree 'Papers')
        $row -and $row.Top -gt $root.Top -and $row.Top -lt (Find-InTree 'Videos').Top
    }
    Save-Screen '22-cloud-expanded'
    # The whole navigation pane has one scroll bar, as in Explorer.
    function Get-HomeRow { [Native]::TreeRows($app.MainWindowHandle) | Where-Object Name -ceq 'Home' | Select-Object -First 1 }
    Check 'the navigation pane is one' { [Native]::Trees($app.MainWindowHandle) -eq 1 }
    [Native]::ScrollTree($app.MainWindowHandle, $true)
    Check 'Home scrolls with the rest' { -not [Native]::InSight($app.MainWindowHandle, (Get-HomeRow)) }
    Save-Screen '22-scrolled-down'
    [Native]::ScrollTree($app.MainWindowHandle, $false)
    Check 'and back' { [Native]::InSight($app.MainWindowHandle, (Get-HomeRow)) }
    Save-Screen '22-scrolled-up'
    Set-Content "$cloud\fresh.txt" 'not uploaded yet'
    Check 'a new file in a cloud appears' { Find-Item 'fresh.txt' }
    New-Item -ItemType Directory "$cloud\Elsewhere" | Out-Null
    Check 'a folder made in a cloud by another program appears' { Find-Item 'Elsewhere' }
    Remove-Item "$cloud\Elsewhere"
    Check 'a folder deleted from a cloud by another program goes' { -not (Find-Item 'Elsewhere') }
    Start-Sleep 2
    Write-Host "      [fresh.txt] $(Get-Status 'fresh.txt')"

    Click-Item 'here.txt' -Right
    Check-MenuIcons 'a file in a cloud'
    Click-Menu 'Always keep on this device'
    Check 'a file is always kept' { (Get-CloudAttributes 'here.txt') -band 0x80000 }
    Check 'a file that is kept is shown as one' { (Get-Status 'here.txt') -like '*Always available on this device*' }
    Click-Item 'online.txt' -Right
    Check 'an online file has no space to free up' {
        (Find-MenuItem 'Always keep on this device') -and -not (Find-MenuItem 'Free up space')
    }
    Send-Keys '{ESC}'
    Click-Item 'Papers' -Right
    Click-Menu 'Always keep on this device'
    Check 'a folder is kept with what is in it' {
        (Get-CloudAttributes 'Papers') -band (Get-CloudAttributes 'Papers\paper.txt') -band 0x80000
    }
    Start-Sleep 1
    Save-Screen '22-cloud-kept'
    # The status in the navigation pane, of a folder that has a green one now.
    function Test-TreeStatus([string] $name) { Test-IconColor (Find-InTree $name) 'G' 28 }
    # Whether a row's icon, or the status on it, has much red (R) or green (G). In the tree the
    # icon is before where the row starts.
    function Test-IconColor($row, [string] $color, [int] $before = 0) {
        $left = $row.Left - $before
        $area = New-Object System.Drawing.Bitmap 28, $row.Height
        $canvas = [System.Drawing.Graphics]::FromImage($area)
        $canvas.CopyFromScreen($left, $row.Top, 0, 0, $area.Size)
        $other = if ($color -eq 'G') { 'R' } else { 'G' }
        $found = 0
        foreach ($x in 0..($area.Width - 1)) {
            foreach ($y in 0..($area.Height - 1)) {
                $dot = $area.GetPixel($x, $y)
                if ($dot.$color -gt $dot.$other + 90 -and $dot.$color -gt $dot.B + 60) { $found++ }
            }
        }
        $canvas.Dispose()
        $area.Dispose()
        return $found -gt 20
    }
    [Native]::ShowRow($app.MainWindowHandle, 'Papers')
    Check 'a folder with an icon of its own has it in the list' { Test-IconColor (Find-Item 'Shapes') 'R' }
    Check 'and in the tree' { Test-IconColor (Find-InTree 'Shapes') 'R' 28 }
    Check 'other folders have the usual one' { -not (Test-IconColor (Find-InTree 'Papers') 'R' 28) }
    Check 'the navigation pane has no statuses at first' { -not (Test-TreeStatus 'Papers') }
    Pick-Options @('Always show availability status') '22-availability-option'
    Check 'the option is the one Explorer has' { (Get-Setting 'NavPaneShowAllCloudStates') -eq 1 }
    Check 'the navigation pane shows statuses' { Test-TreeStatus 'Papers' }
    Save-Screen '22-cloud-tree-statuses'
    Set-Setting 'NavPaneShowAllCloudStates' 0
    Check 'and stops when it is turned off in Explorer' { -not (Test-TreeStatus 'Papers') }
    Click-Item 'here.txt' -Right
    Save-Screen '22-cloud-kept-menu'
    Click-Menu 'Always keep on this device'
    Check 'a file is no longer always kept' { -not ((Get-CloudAttributes 'here.txt') -band 0x180000) }
    Click-Item 'here.txt' -Right
    Click-Menu 'Free up space'
    Check 'the space of a file is to be freed up' { (Get-CloudAttributes 'here.txt') -band 0x100000 }
    Check 'nothing was downloaded' { (Get-CloudAttributes 'program.exe') -band 0x400000 }

    Click-Item 'Papers'
    Send-Keys '{ENTER}'
    Check 'a folder in a cloud opens' { Find-Item 'paper.txt' }
    # Under This PC the tree would have opened down to it.
    Check 'it is shown under the cloud, not under This PC' {
        @([Native]::TreeRows($app.MainWindowHandle) | Where-Object Name -ceq 'Papers').Count -eq 1
    }
    Save-Screen '22-cloud-folder'
    # The address bar starts with OneDrive, the cloud's name and then its folders.
    [Native]::ShowRow($app.MainWindowHandle, 'Pretend Cloud')
    $x, $y = [Native]::DriveArrow($app.MainWindowHandle)
    Click-At ($x - 40) $y # after the icon
    Check 'the address bar starts at the cloud' {
        $app.Refresh()
        $app.MainWindowTitle -like 'OneDrive - rsfe-*' -and (Find-Item 'online.txt')
    }
    Save-Screen '22-cloud-address'
    Send-Keys '%{LEFT}'
    Check 'back in its folder' { Find-Item 'paper.txt' }
    Send-Keys '^+n'
    Send-Keys 'Fresh{ENTER}'
    Check 'a folder can be made in a cloud' { Test-Path "$cloud\Papers\Fresh" }
    # By way of the cloud, as a click on the folder that is selected would start naming it.
    Click-InTree 'Pretend Cloud'
    Click-InTree 'Papers'
    Send-Keys '{RIGHT}'
    Click-InTree 'Fresh'
    Check 'a folder under a cloud opens with a click' { -not (Find-Item 'Fresh') -and -not (Find-Item 'paper.txt') }
    Send-Keys '{F2}'
    Send-Keys 'Renamed{ENTER}'
    Check 'a folder under a cloud is renamed' { (Test-Path "$cloud\Papers\Renamed") -and (Find-InTree 'Renamed') }
    Save-Screen '22-cloud-deeper'
    Send-Keys '{DELETE}'
    Check 'a folder under a cloud is deleted' { -not (Test-Path "$cloud\Papers\Renamed") -and -not (Find-InTree 'Renamed') }
    Check 'its parent is shown then' { Find-Item 'paper.txt' }
    Click-InTree 'Pretend Cloud' -Right
    Check 'a cloud itself can be opened but not deleted' { (Find-MenuItem 'Open') -and -not (Find-MenuItem 'Delete') }
    Check-MenuIcons 'a cloud'
    Send-Keys '{ESC}'

    Send-Keys '^l'
    Send-Keys "$folder{ENTER}"
    Check 'back from a cloud' { Find-Item 'one.txt' }
    Check 'other folders have no Status column' { (Get-Status 'one.txt') -notlike '*vailable*' }
    Save-Screen '22-after-cloud'
    Remove-Cloud
    # This PC, which may be out of sight in the tree.
    Send-Keys '%{UP}'
    Send-Keys '%{UP}'
    Send-Keys '{F5}'
    Check 'a cloud that was removed goes' { -not (Find-InTree 'Pretend Cloud') }
    Send-Keys '^l'
    Send-Keys "$folder{ENTER}"
    Check 'the folder is back' { Find-Item 'one.txt' }

    # The spacing of the menus and their submenus.
    Click-Item 'one.txt' -Right
    Click-Menu 'Open with'
    Check-MenuSpacing 'Open with'
    Send-Keys '{ESC}{ESC}'
    Click-Item 'events.log' -Right
    Click-Menu 'Open with'
    Check-MenuSpacing 'Open with for a log'
    Send-Keys '{ESC}{ESC}'
    $x, $y = [Native]::EmptySpace($app.MainWindowHandle)
    Click-At $x $y -Right
    Click-Menu 'New'
    Check-MenuSpacing 'New on the right-click menu'
    Send-Keys '{ESC}{ESC}'
    Click-Button 'New'
    Check-MenuSpacing 'New'
    Send-Keys '{ESC}'
    foreach ($submenu in 'More', 'Group by') {
        Click-Button 'Sort'
        Click-Menu $submenu
        Check-MenuSpacing "Sort, $submenu"
        if ($submenu -eq 'Group by') {
            Check 'greyed items without icons have nothing beside them' {
                # The one on the submenu.
                $item = Find-MenuItem 'Ascending'
                $row = New-Object System.Drawing.Bitmap 24, 1
                $canvas = [System.Drawing.Graphics]::FromImage($row)
                $canvas.CopyFromScreen($item.Left + 2, $item.Top + $item.Height / 2, 0, 0, $row.Size)
                -not (0..23 | Where-Object { $row.GetPixel($_, 0).GetBrightness() -lt 0.95 })
            }
        }
        Send-Keys '{ESC}{ESC}'
    }
    Click-Button 'View'
    Click-Menu 'Show'
    Check-MenuSpacing 'View, Show'
    Send-Keys '{ESC}{ESC}'
    Click-Button 'See more'
    Check-MenuSpacing 'See more'
    Send-Keys '{ESC}'
    $x, $y = [Native]::Heading($app.MainWindowHandle)
    Click-At $x $y -Right
    Check-MenuSpacing 'the column headings'
    Send-Keys '{ESC}'
    $x, $y = [Native]::DriveArrow($app.MainWindowHandle)
    Click-At $x $y
    Check-MenuSpacing 'the address bar'
    Send-Keys '{ESC}'

    # Group by. The types are folder, program, picture and text document, which .log files are too.
    Group-By 'Type'
    Check 'Group by Type makes 4 groups' { [Native]::Groups($app.MainWindowHandle) -eq 4 }
    Check 'the rows are in the order of their groups' {
        $names = [Native]::Rows($app.MainWindowHandle).Name
        $picture = [array]::IndexOf($names, 'picture.png')
        $picture -ge 0 -and $picture -lt [array]::IndexOf($names, 'one.txt')
    }
    Save-Screen '8-group-by-type'
    Send-Keys '^+5'
    Start-Sleep 1
    Save-Screen '9-group-by-in-list-view'
    Send-Keys '^+6'
    Group-By '(None)'
    Check 'Group by (None) takes the groups away' {
        $names = [Native]::Rows($app.MainWindowHandle).Name
        [Native]::Groups($app.MainWindowHandle) -eq 0 -and
            [array]::IndexOf($names, 'one.txt') -lt [array]::IndexOf($names, 'picture.png')
    }

    # Search. Windows Search is off on this computer, so this goes through the files.
    Set-Content "$folder\Alpha\Inner\deep report.txt" 'deep'
    Send-Keys '^f'
    Send-Keys 'report{ENTER}'
    Check 'search finds a file in a subfolder' { (Find-Item 'deep report.txt') -and -not (Find-Item 'one.txt') }
    Check 'the title says what was searched for' {
        $app.Refresh()
        $app.MainWindowTitle -like 'report - Search Results in rsfe-test-*'
    }
    Start-Sleep 1
    Save-Screen '10-search-results'
    Click-SearchButton
    Check 'the cross closes a search that has finished' {
        $app.Refresh()
        $app.MainWindowTitle -like 'rsfe-test-*' -and (Find-Item 'one.txt')
    }
    Send-Keys '%{LEFT}'
    Check 'Back opens it again' { (Find-Item 'deep report.txt') -and -not (Find-Item 'one.txt') }
    Set-Content "$folder\top report.txt" 'top'
    Click-Button 'Search options'
    Save-Screen '10-search-options'
    Click-Menu 'Current folder'
    Check 'Current folder leaves out the subfolders' {
        (Find-Item 'top report.txt') -and -not (Find-Item 'deep report.txt')
    }
    Start-Sleep 1
    Check 'and still does when it has finished' {
        (Find-Item 'top report.txt') -and -not (Find-Item 'deep report.txt')
    }
    Save-Screen '10-search-current-folder'
    Check 'its temporary file is gone' { -not (Test-Path "$env:TEMP\rs-file-explorer-*.search-ms") }
    Click-Button 'Close search'
    Send-Keys '^f'
    Send-Keys 'report{ENTER}'
    Check 'the next search is of the current folder too' {
        (Find-Item 'top report.txt') -and -not (Find-Item 'deep report.txt')
    }
    Remove-Item "$folder\top report.txt"
    Click-Button 'Search options'
    Click-Menu 'All subfolders'
    Check 'All subfolders searches them again' {
        (Find-Item 'deep report.txt') -and -not (Find-Item 'top report.txt')
    }
    Click-Item 'deep report.txt'
    Send-Keys '{F2}'
    Send-Keys '^a'
    Send-Keys 'renamed.txt{ENTER}'
    Check 'rename a search result' { (Test-Path "$folder\Alpha\Inner\renamed.txt") -and (Find-Item 'renamed.txt') }
    Send-Keys '^z'
    Check 'undo that' { (Test-Path "$folder\Alpha\Inner\deep report.txt") -and (Find-Item 'deep report.txt') }
    Click-Item 'deep report.txt'
    Send-Keys '{DELETE}'
    if (-not (Wait-For { -not (Test-Path "$folder\Alpha\Inner\deep report.txt") } 3)) { Send-Keys '{ENTER}' }
    Check 'delete a search result' {
        -not (Test-Path "$folder\Alpha\Inner\deep report.txt") -and -not (Find-Item 'deep report.txt')
    }
    Send-Keys '^z'
    Check 'undo puts it back in the results' { Find-Item 'deep report.txt' }
    Click-Item 'deep report.txt' -Right
    Save-Screen '11-search-result-menu'
    Click-Menu 'Open file location'
    Check 'Open file location goes to its folder' {
        $app.Refresh()
        $app.MainWindowTitle -like 'Inner - *' -and (Find-Item 'deep report.txt')
    }
    Send-Keys '%{LEFT}'
    Check 'Back returns to the results' {
        $app.Refresh()
        $app.MainWindowTitle -like 'report - Search Results*' -and (Find-Item 'deep report.txt')
    }
    Send-Keys '^+8'
    Start-Sleep 1
    Save-Screen '12-search-results-in-content-view'
    Send-Keys '^+6'
    Send-Keys '^f'
    Send-Keys 'zzznone{ENTER}'
    Check 'a search can find nothing' { -not [Native]::Rows($app.MainWindowHandle) }
    Start-Sleep 2
    Save-Screen '13-nothing-found'
    Send-Keys '%{LEFT}'
    Check 'Back returns to the search before it' {
        $app.Refresh()
        $app.MainWindowTitle -like 'report - Search Results*' -and (Find-Item 'deep report.txt')
    }
    Set-Content "$folder\late report.txt" 'late'
    Send-Keys '{F5}'
    Check 'F5 searches again' { Find-Item 'late report.txt' }
    Remove-Item "$folder\late report.txt"
    Check 'a result that another app deletes goes from the list' {
        (Find-Item 'deep report.txt') -and -not (Find-Item 'late report.txt')
    }
    Click-Button 'Close search'
    Check 'Close search goes back to the folder' {
        $app.Refresh()
        $app.MainWindowTitle -like 'rsfe-test-*' -and (Find-Item 'one.txt')
    }
    Save-Screen '13-search-closed'

    # Results that are in different folders, dragged together.
    New-Item -ItemType Directory "$folder\drag to" | Out-Null
    Set-Content "$folder\drag 1.txt" '1'
    Set-Content "$folder\Alpha\Inner\drag 2.txt" '2'
    Send-Keys '^f'
    Send-Keys '"drag"{ENTER}'
    Check 'a search with quotes' { (Find-Item 'drag to') -and (Find-Item 'drag 1.txt') -and (Find-Item 'drag 2.txt') }
    Start-Sleep 1
    Click-Item 'drag 1.txt'
    Send-Keys '+{DOWN}'
    Drag-Item 'drag 1.txt' 'drag to'
    Check 'dragging results moves them from their own folders' {
        (Test-Path "$folder\drag to\drag 1.txt") -and (Test-Path "$folder\drag to\drag 2.txt") -and
            -not (Test-Path "$folder\drag 1.txt") -and -not (Test-Path "$folder\Alpha\Inner\drag 2.txt")
    }
    Click-Button 'Close search'
    Remove-Item -Recurse "$folder\drag to"

    # The filters of Search options go into the text.
    Send-Keys '^f'
    Send-Keys '*.*{ENTER}'
    Check 'a search for everything' { (Find-Item 'picture.png') -and (Find-Item 'one.txt') }
    Click-Button 'Search options'
    Click-Menu 'Kind'
    Check-MenuSpacing 'Search options, Kind'
    Save-Screen '13-search-kinds'
    Click-Menu 'Picture'
    Check 'Kind shows pictures only' { (Find-Item 'picture.png') -and -not (Find-Item 'one.txt') }
    Click-Button 'Search options'
    Click-Menu 'Size'
    Click-Menu 'Tiny (0 - 16 KB)'
    Check 'Size is added to it' {
        $app.Refresh()
        $app.MainWindowTitle -like '*kind:=picture size:tiny - *' -and
            (Find-Item 'picture.png') -and -not (Find-Item 'one.txt')
    }
    Click-Button 'Search options'
    Click-Menu 'Date modified'
    Click-Menu 'Last year'
    Check 'and Date modified' { -not [Native]::Rows($app.MainWindowHandle) }
    Click-Button 'Search options'
    Click-Menu 'Date modified'
    Save-Screen '13-search-dates'
    Click-Menu 'Today'
    Check 'another date takes its place' {
        $app.Refresh()
        $app.MainWindowTitle -like '*size:tiny datemodified:today - *' -and (Find-Item 'picture.png')
    }
    Save-Screen '13-search-filtered'
    Click-Button 'Close search'
    Send-Keys '^f'
    Send-Keys '*t*{ENTER}'
    Check 'the next search has the same filters' {
        $app.Refresh()
        $app.MainWindowTitle -like '*datemodified:today kind:=picture size:tiny - *' -and
            (Find-Item 'picture.png') -and -not (Find-Item 'one.txt')
    }
    Click-Button 'Search options'
    Click-Menu 'Size'
    Save-Screen '13-search-sizes'
    Click-Menu 'Any size'
    Check 'Any size takes that filter away' {
        $app.Refresh()
        $app.MainWindowTitle -like '*datemodified:today kind:=picture - *'
    }
    Send-Keys '^f'
    Send-Keys '*t*{ENTER}'
    Check 'deleting the filters from the text does too' { (Find-Item 'one.txt') }
    Click-Button 'Close search'
    Send-Keys '^f'
    Send-Keys '*o*{ENTER}'
    Check 'and they stay away' {
        $app.Refresh()
        $app.MainWindowTitle -like '`*o`* - Search Results*' -and (Find-Item 'one.txt')
    }
    Click-Button 'Close search'
    Check 'back from the filters' { Find-Item 'one.txt' }

    # File contents and System files are Windows' own settings.
    $key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\Search'
    Set-Content "$folder\inside.txt" 'zebraword'
    Send-Keys '^f'
    Send-Keys 'zebraword{ENTER}'
    Start-Sleep 2
    Check 'a search is not of what is in the files' { -not (Find-Item 'inside.txt') }
    Click-Button 'Search options'
    Click-Menu 'File contents'
    Check 'File contents searches that too' { Find-Item 'inside.txt' }
    Check 'and is the setting Explorer has' {
        (Get-ItemProperty "$key\PrimaryProperties\UnindexedLocations").SearchOnly -eq 0
    }
    Click-Button 'Search options'
    Save-Screen '13-search-contents'
    Click-Menu 'File contents'
    Check 'it can be turned off again' { -not (Find-Item 'inside.txt') }
    Click-Button 'Search options'
    Click-Menu 'System files'
    Check 'System files is on until it is turned off' {
        (Get-ItemProperty "$key\Preferences").SystemFolders -eq 0
    }
    Click-Button 'Search options'
    Click-Menu 'System files'
    Check 'and can be turned on again' {
        (Get-ItemProperty "$key\Preferences").SystemFolders -eq 1
    }
    Click-Button 'Search options'
    Click-Menu 'Change indexed locations'
    Check 'Change indexed locations opens Indexing Options' {
        $null -ne [Native]::MessageText('Indexing Options')
    }
    Start-Sleep 1
    Save-Screen '13-search-indexing'
    Send-Keys '{ESC}'
    Check 'Indexing Options closes' { $null -eq [Native]::MessageText('Indexing Options') }
    Click-Button 'Close search'

    # The Search tab of Folder Options, whose settings are Windows' own too.
    $boxes = @{
        Index = "&Don't use the index when searching in file folders for system files (searches might take longer)"
        System = 'Include s&ystem directories'
        Archives = 'Include &compressed files (ZIP, CAB...)'
        Contents = 'Always &search file names and contents (this might take several minutes)'
    }
    function Get-Boxes { "$('Index', 'System', 'Archives', 'Contents' | ForEach-Object { [Native]::OptionButton($boxes[$_])[3] })" }
    New-Item -ItemType Directory "$folder\packing\In zebraword" | Out-Null
    Set-Content "$folder\packing\In zebraword\zebraword packed.txt" 'packed'
    Set-Content "$folder\packing\zebraword run.bat" '@echo ran'
    Compress-Archive "$folder\packing\*" "$folder\pack.zip"
    Remove-Item -Recurse "$folder\packing"
    Set-Content "$folder\pack.zip" -Stream 'Zone.Identifier' "[ZoneTransfer]`r`nZoneId=3"
    Set-Content "$folder\zebraword plain.txt" 'plain'
    Send-Keys '^f'
    Send-Keys 'zebraword{ENTER}'
    Check 'a search is not of what is in ZIP files' {
        (Find-Item 'zebraword plain.txt') -and -not (Find-Item 'zebraword packed.txt')
    }
    Open-Options 'Search'
    Check 'the Search tab starts with what Windows has' { (Get-Boxes) -eq '0 1 0 0' }
    Save-Screen '13-options-search'
    Click-OptionButton $boxes.Archives
    Send-Keys '{ENTER}'
    Check 'ticking compressed files searches again, in them too' {
        (Find-Item 'zebraword packed.txt') -and (Find-Item 'In zebraword') -and (Find-Item 'zebraword plain.txt')
    }
    Check 'only that setting was written' {
        (Get-Setting 'ArchivedFiles' 'Search\Preferences') -eq 1 -and
            $null -eq (Get-Setting 'WholeFileSystem' 'Search\Preferences')
    }
    Start-Sleep 1
    Save-Screen '13-search-in-zip'
    Click-Item 'zebraword run.bat' -Right
    Check 'a script in a ZIP file has no Run as administrator' {
        (Find-MenuItem 'Open') -and -not (Find-MenuItem 'Run as administrator')
    }
    Send-Keys '{ESC}'
    Click-Item 'zebraword packed.txt' -Right
    Check 'what is in a ZIP file can be opened' { Find-MenuItem 'Open' }
    Check 'but not deleted, renamed or cut' {
        -not (Find-MenuItem 'Delete') -and -not (Find-MenuItem 'Rename') -and -not (Find-MenuItem 'Cut')
    }
    Save-Screen '13-search-in-zip-menu'
    Click-Menu 'Properties'
    Start-Sleep 2
    Save-Screen '13-search-in-zip-properties'
    Send-Keys '{ESC}'
    [Native]::SetForegroundWindow($app.MainWindowHandle) | Out-Null
    Click-Item 'zebraword packed.txt'
    Send-Keys '{ENTER}'
    $opened = { Get-Process | Where-Object { $_.Id -ne $app.Id -and $_.MainWindowTitle -like '*zebraword packed*' } }
    Check 'Enter opens it with its app' $opened
    Start-Sleep 1
    Save-Screen '13-search-in-zip-opened'
    & $opened | Stop-Process
    $unpacked = @(Get-ChildItem -Recurse -File "$env:TEMP\RS File Explorer")
    Check 'it was unpacked for that, marked as from the internet like the ZIP file' {
        $unpacked.Count -eq 1 -and $unpacked[0].IsReadOnly -and (Get-Content $unpacked[0].FullName) -eq 'packed' -and
            (Get-Content $unpacked[0].FullName -Stream 'Zone.Identifier') -contains 'ZoneId=3'
    }
    Remove-Item -Recurse -Force "$env:TEMP\RS File Explorer"
    [Native]::SetForegroundWindow($app.MainWindowHandle) | Out-Null
    Click-Item 'In zebraword'
    Send-Keys '{ENTER}'
    $shown = { (New-Object -ComObject Shell.Application).Windows() | Where-Object LocationName -eq 'In zebraword' }
    Check 'Explorer shows a folder in a ZIP file' $shown
    Start-Sleep 1
    Save-Screen '13-search-in-zip-folder'
    & $shown | ForEach-Object { $_.Quit() }
    Start-Sleep 1
    [Native]::SetForegroundWindow($app.MainWindowHandle) | Out-Null
    Click-Item 'zebraword packed.txt' -Right
    Click-Menu 'Open file location'
    Check 'Open file location goes to the ZIP file' {
        $app.Refresh()
        $app.MainWindowTitle -like 'rsfe-test-*' -and (Find-Item 'pack.zip')
    }
    Send-Keys '%{LEFT}'
    Check 'Back searches again' { Find-Item 'zebraword packed.txt' }
    Open-Options 'Search'
    Check 'the Search tab remembers it' { (Get-Boxes) -eq '0 1 1 0' }
    Click-OptionButton $boxes.Archives
    Click-OptionButton $boxes.Contents
    Click-OptionButton $boxes.System
    Click-OptionButton $boxes.Index
    Send-Keys '{ENTER}'
    Check 'ticking names and contents looks inside files' {
        (Find-Item 'inside.txt') -and -not (Find-Item 'zebraword packed.txt')
    }
    Check 'all four are the settings Explorer has' {
        (Get-Setting 'WholeFileSystem' 'Search\Preferences') -eq 1 -and
            (Get-Setting 'SystemFolders' 'Search\Preferences') -eq 0 -and
            (Get-Setting 'ArchivedFiles' 'Search\Preferences') -eq 0 -and
            (Get-Setting 'SearchOnly' 'Search\PrimaryProperties\UnindexedLocations') -eq 0
    }
    Open-Options 'Search'
    Check 'and are ticked so' { (Get-Boxes) -eq '1 0 0 1' }
    foreach ($box in 'Contents', 'System', 'Index') { Click-OptionButton $boxes[$box] }
    Send-Keys '{ENTER}'
    Check 'without them only names are searched' {
        (Find-Item 'zebraword plain.txt') -and -not (Find-Item 'inside.txt')
    }
    Click-Button 'Close search'
    Remove-Item "$folder\inside.txt", "$folder\pack.zip", "$folder\zebraword plain.txt"

    # A long search is a process of its own, which stops when the search is left.
    $name = [System.IO.Path]::GetFileNameWithoutExtension($Exe)
    Send-Keys '^l'
    Send-Keys "$env:SystemRoot{ENTER}"
    Send-Keys '^f'
    Send-Keys 'zzznone{ENTER}'
    Check 'a long search goes on by itself' { @(Get-Process $name).Count -eq 2 }
    Save-Screen '14-searching'
    Click-SearchButton
    Check 'the cross stops it' { @(Get-Process $name).Count -eq 1 }
    Check 'and stays on the search' {
        $app.Refresh()
        $app.MainWindowTitle -like 'zzznone - Search Results*'
    }
    Save-Screen '14-search-stopped'
    Click-SearchButton
    Check 'a second click closes it' { Find-Item 'System32' }
    Send-Keys '^l'
    Send-Keys "$folder{ENTER}"
    Check 'back in the folder' { Find-Item 'one.txt' }

    # The taskbar button's list has the Quick access links.
    Click-Item 'Alpha' -Right
    Click-Menu 'Pin to Quick access'
    Start-Sleep 3
    Click-InShell '*RS File Explorer*' -Right
    Check 'a pinned folder is on the list of the taskbar button' { Find-InShell 'Alpha' }
    Check 'under its own heading' { Find-InShell 'Quick access' }
    Start-Sleep 1
    Save-Screen '15-taskbar-list'
    Click-InShell 'Alpha'
    Check 'clicking it there opens a window at the folder' {
        Get-Process $name | Where-Object MainWindowTitle -like 'Alpha - *'
    }
    Save-Screen '15-opened-from-taskbar'
    Get-Process $name | Where-Object Id -ne $app.Id | Stop-Process
    [Native]::SetForegroundWindow($app.MainWindowHandle) | Out-Null
    Start-Sleep 1
    Click-Item 'Alpha' -Right
    Click-Menu 'Unpin from Quick access'
    Start-Sleep 3
    Click-InShell '*RS File Explorer*' -Right
    Start-Sleep 1
    Check 'an unpinned folder is gone from the list' {
        (Find-InShell 'Quick access') -and -not (Find-InShell 'Alpha')
    }
    Save-Screen '15-taskbar-list-unpinned'
    Send-Keys '{ESC}'
    [Native]::SetForegroundWindow($app.MainWindowHandle) | Out-Null
    Start-Sleep 1

    # The settings shared with File Explorer. First changed elsewhere, as Explorer would.
    Set-Content "$folder\hidden.txt" 'h'
    (Get-Item "$folder\hidden.txt").Attributes = 'Hidden'
    Set-Content "$folder\protected.txt" 'p'
    (Get-Item "$folder\protected.txt" -Force).Attributes = 'Hidden, System'
    foreach ($name in 'plain.unknowntype', 'library.dll', 'page.html', 'pack.zip', '.gitignore', 'README') {
        Set-Content "$folder\$name" 'x'
    }
    $shortcut = (New-Object -ComObject WScript.Shell).CreateShortcut("$folder\link.lnk")
    $shortcut.TargetPath = "$folder\one.txt"
    $shortcut.Save()
    Set-Content "$folder\squeezed.txt" ('squeezed ' * 5000)
    compact.exe /c "$folder\squeezed.txt" | Out-Null
    Check 'the new files are listed too' { (Find-Item 'squeezed.txt') -and (Find-Item 'README') }
    Check 'hidden files are not' { -not (Find-Item 'hidden.txt') -and -not (Find-Item 'protected.txt') }
    Set-Setting 'Hidden' 1
    Check 'showing hidden files in Explorer shows them here' {
        (Find-Item 'hidden.txt') -and -not (Find-Item 'protected.txt')
    }
    Set-Setting 'ShowSuperHidden' 1
    Check 'and protected ones' { Find-Item 'protected.txt' }
    Set-Setting 'Hidden' 2
    Check 'which need both settings' { -not (Find-Item 'hidden.txt') -and -not (Find-Item 'protected.txt') }
    foreach ($hide in 0, 1) {
        Set-Setting 'HideFileExt' $hide
        # Asked from a new process, as Windows remembers the setting in each.
        $wanted = powershell -NoProfile -Command "(New-Object -ComObject Shell.Application).NameSpace('$folder').Items() | ForEach-Object { `$_.Name }"
        Check "the names are those Windows gives with HideFileExt $hide" {
            -not (Compare-Object @($wanted) @([Native]::Rows($app.MainWindowHandle).Name))
        }
        Write-Host "      Windows: $(@($wanted | Sort-Object) -join ', ')"
        Write-Host "      app:     $(@([Native]::Rows($app.MainWindowHandle).Name | Sort-Object) -join ', ')"
    }
    Save-Screen '17-extensions-hidden'
    Click-Item 'one'
    Send-Keys '{F2}'
    Send-Keys 'uno{ENTER}'
    Check 'a rename keeps the hidden extension' {
        (Test-Path "$folder\uno.txt") -and -not (Test-Path "$folder\uno") -and (Find-Item 'uno')
    }
    Send-Keys '^z'
    Check 'undo that rename too' { (Test-Path "$folder\one.txt") -and (Find-Item 'one') }
    Set-Setting 'ShowStatusBar' 0
    Check 'the status bar can be hidden' { -not [Native]::HasStatusBar($app.MainWindowHandle) }
    Set-Setting 'FullPath' 1 'CabinetState'
    Check 'the title can have the full path' {
        $app.Refresh()
        $app.MainWindowTitle -eq "$folder - RS File Explorer"
    }
    Set-Setting 'UseCompactMode' 1
    Start-Sleep 1
    Save-Screen '17-compact-no-status-bar'

    # Then changed here, with File Explorer open at the same folder.
    Start-Process explorer.exe $folder
    Check 'File Explorer opens' { Get-ExplorerNames | Where-Object { $_ -eq 'one' } }
    Write-Host "      $(@(Get-ExplorerNames) -join ', ')"
    [Native]::SetForegroundWindow($app.MainWindowHandle) | Out-Null
    Start-Sleep 1
    Pick-Options -shot '17-options' @(
        'Hide extensions for known file types', 'Show hidden files, folders, and drives',
        'Show status bar', 'Decrease space between items (compact view)',
        'Show encrypted or compressed NTFS files in color', 'Always show icons, never thumbnails')
    Check 'Options changes the settings Explorer has' {
        (Get-Setting 'HideFileExt') -eq 0 -and (Get-Setting 'Hidden') -eq 1 -and
            (Get-Setting 'ShowStatusBar') -eq 1 -and (Get-Setting 'UseCompactMode') -eq 0 -and
            (Get-Setting 'ShowEncryptCompressedColor') -eq 1 -and (Get-Setting 'IconsOnly') -eq 1
    }
    Check 'and leaves the others as they are' {
        (Get-Setting 'ShowSuperHidden') -eq 1 -and (Get-Setting 'FullPath' 'CabinetState') -eq 1 -and
            $null -eq (Get-Setting 'HideDrivesWithNoMedia')
    }
    Check 'the app follows them' {
        (Find-Item 'one.txt') -and (Find-Item 'hidden.txt') -and [Native]::HasStatusBar($app.MainWindowHandle)
    }
    Save-Screen '17-shared-settings'
    Check 'and so does the open File Explorer window' {
        $names = @(Get-ExplorerNames)
        $names -contains 'one.txt' -and $names -contains 'hidden.txt'
    }
    Write-Host "      $(@(Get-ExplorerNames) -join ', ')"
    $shell = New-Object -ComObject Shell.Application
    $shell.Windows() | ForEach-Object { $_.Left = 0; $_.Top = 0; $_.Width = 900; $_.Height = 700 }
    Start-Sleep 1
    [Native]::SetForegroundWindow([IntPtr]@($shell.Windows())[0].HWND) | Out-Null
    Start-Sleep 1
    Save-Screen '17-explorer-with-them'
    $shell.Windows() | ForEach-Object { $_.Quit() }
    [Native]::SetForegroundWindow($app.MainWindowHandle) | Out-Null
    Start-Sleep 1
    Send-Keys '^+2'
    Start-Sleep 2
    Check 'photos have icons when thumbnails are turned off' { (Find-Item 'picture.png') -and -not (Test-Thumbnail) }
    Save-Screen '17-icons-only'
    Set-Setting 'IconsOnly' 0
    Check 'and thumbnails again when they are turned on' { Test-Thumbnail }
    Save-Screen '17-thumbnails-again'
    Send-Keys '^+7'
    Start-Sleep 2
    Save-Screen '17-colors-in-tiles'
    Send-Keys '^+6'
    # An option of the app's own.
    Pick-Options @('Show the Quick access panel')
    $own = 'HKCU:\Software\RS File Explorer'
    Check 'the app keeps its own options to itself' { (Get-ItemProperty $own).QuickAccess -eq 0 }
    Pick-Options @('Show the Quick access panel')
    Check 'and they can be turned on again' { (Get-ItemProperty $own).QuickAccess -eq 1 }

    # Apply, which leaves the dialog open.
    Open-Options 'View'
    Check 'Apply is greyed at first' { [Native]::OptionButton('&Apply')[2] -eq 0 }
    Click-Options 'Show status bar'
    Check 'a change makes it available' { [Native]::OptionButton('&Apply')[2] -eq 1 }
    Click-Options 'Show status bar'
    Check 'and undoing the change greys it again' { [Native]::OptionButton('&Apply')[2] -eq 0 }
    Click-Options 'Show status bar'
    Click-OptionButton '&Apply'
    Check 'Apply applies the change with the dialog open' {
        -not [Native]::HasStatusBar($app.MainWindowHandle) -and (Get-Setting 'ShowStatusBar') -eq 0 -and
            [Native]::OptionButton('&Apply')[2] -eq 0
    }
    Save-Screen '17-applied'
    Click-Options 'Hide extensions for known file types'
    Send-Keys '{ESC}'
    Check 'Cancel leaves what was applied, and drops the rest' {
        $null -eq [Native]::OptionButton('&Apply') -and (Get-Setting 'ShowStatusBar') -eq 0 -and
            (Get-Setting 'HideFileExt') -eq 0 -and (Find-Item 'one.txt')
    }

    # Keeping the settings separate from File Explorer's.
    $share = 'Share these settings with File Explorer'
    Set-Setting 'ShowStatusBar' 1
    Check 'the settings are shared at first' { [Native]::HasStatusBar($app.MainWindowHandle) }
    Pick-Options @($share, 'Show status bar') '17-separate'
    Check 'separate settings change only the app' {
        (Get-ItemProperty $own).ShareWithExplorer -eq 0 -and (Get-ItemProperty $own).ShowStatusBar -eq 0 -and
            (Get-Setting 'ShowStatusBar') -eq 1 -and -not [Native]::HasStatusBar($app.MainWindowHandle)
    }
    Check 'and the others start as they were' { (Find-Item 'one.txt') -and (Find-Item 'hidden.txt') }
    Set-Setting 'HideFileExt' 1
    Set-Setting 'Hidden' 2
    Set-Setting 'IconsOnly' 1
    Start-Sleep 3
    Check 'a change in Explorer leaves the app alone' { (Find-Item 'one.txt') -and (Find-Item 'hidden.txt') }
    Send-Keys '^+2'
    Send-Keys '{F5}'
    Check 'the app has thumbnails though Explorer has icons only' { Test-Thumbnail }
    Save-Screen '17-separate-thumbnails'
    Pick-Options @('Always show icons, never thumbnails')
    Start-Sleep 2
    Check 'the app can have icons only too' { (Find-Item 'picture.png') -and -not (Test-Thumbnail) }
    Pick-Options @('Always show icons, never thumbnails')
    Check 'and thumbnails again, without changing Explorer' {
        (Test-Thumbnail) -and (Get-Setting 'IconsOnly') -eq 1
    }
    Send-Keys '^+6'
    Open-Options 'View'
    Click-Options $share
    Start-Sleep 1
    Save-Screen '17-shared-again'
    Send-Keys '{ENTER}'
    Check 'sharing again uses what Explorer has' {
        (Find-Item 'one') -and -not (Find-Item 'hidden.txt') -and -not (Find-Item 'hidden') -and
            [Native]::HasStatusBar($app.MainWindowHandle)
    }
    Check 'and changes nothing there' {
        (Get-Setting 'HideFileExt') -eq 1 -and (Get-Setting 'Hidden') -eq 2 -and
            (Get-Setting 'IconsOnly') -eq 1 -and (Get-Setting 'ShowStatusBar') -eq 1
    }
    Pick-Options @($share)
    Check "the app's own settings come back" {
        (Find-Item 'one.txt') -and (Find-Item 'hidden.txt') -and -not [Native]::HasStatusBar($app.MainWindowHandle)
    }
    Pick-Options @($share, 'Hide extensions for known file types')
    Check 'a setting changed along with sharing changes in Explorer' {
        (Get-Setting 'HideFileExt') -eq 0 -and (Get-Setting 'Hidden') -eq 2 -and (Find-Item 'one.txt')
    }
    Set-Setting 'Hidden' 1
    Set-Setting 'IconsOnly' 0
    Check 'and Explorer changes the app again' { Find-Item 'hidden.txt' }

    # Browse folders, which isn't shared with File Explorer.
    $name = [System.IO.Path]::GetFileNameWithoutExtension($Exe)
    Set-Setting 'ShowStatusBar' 1
    $explorers = (Get-ItemProperty "$explorerKey\CabinetState" -ErrorAction SilentlyContinue).Settings
    Open-Options 'General'
    Check 'folders open in the same window at first' {
        [Native]::OptionButton('Open each folder in the sa&me window')[3] -eq 1
    }
    Save-Screen '18-general-same'
    Click-OptionButton 'Open each folder in its own &window'
    Save-Screen '18-general'
    Send-Keys '{ENTER}'
    Check 'the app remembers that folders get their own window' {
        (Get-ItemProperty $own).OpenInOwnWindow -eq 1
    }
    Check 'File Explorer keeps its own choice' {
        "$explorers" -eq "$((Get-ItemProperty "$explorerKey\CabinetState").Settings)"
    }
    Click-Item 'page.html' # not the selected one, which a click would start naming
    Send-Keys '{HOME}' # to Alpha
    Send-Keys '{ENTER}'
    Check 'a folder opens in a window of its own' {
        Get-Process $name | Where-Object { $_.Id -ne $app.Id -and $_.MainWindowTitle -like '*Alpha - *' }
    }
    Check 'and the first window stays where it was' { Find-Item 'one.txt' }
    Save-Screen '18-own-window'
    Get-Process $name | Where-Object Id -ne $app.Id | Stop-Process
    [Native]::SetForegroundWindow($app.MainWindowHandle) | Out-Null
    Start-Sleep 1
    Open-Options 'General'
    Click-OptionButton 'Open each folder in the sa&me window'
    Send-Keys '{ENTER}'

    Click-Item 'one.txt'
    Send-Keys '{HOME}' # to Alpha
    Send-Keys '{ENTER}'
    Check 'open a folder' { Find-Item 'Inner' }
    Send-Keys '%{UP}'
    Check 'back up from it' { Find-Item 'one.txt' }

    # Click items as follows, which isn't shared either.
    $explorers = if ((Get-ItemProperty $explorerKey).ShellState) {
        [BitConverter]::ToString((Get-ItemProperty $explorerKey).ShellState)
    }
    $byBrowser = 'Underline icon titles consistent with my &browser'
    $byPointing = 'Underline icon titles only when I &point at them'
    Open-Options 'General'
    Check 'items open with a double click at first' {
        [Native]::OptionButton('&Double-click to open an item (single-click to select)')[3] -eq 1
    }
    Check 'with no choice of underlines' {
        [Native]::OptionButton($byBrowser)[2] -eq 0 -and [Native]::OptionButton($byPointing)[2] -eq 0
    }
    Save-Screen '19-double-click'
    Click-OptionButton '&Single-click to open an item (point to select)'
    Check 'with a single click there is one' {
        [Native]::OptionButton($byBrowser)[2] -eq 1 -and [Native]::OptionButton($byPointing)[2] -eq 1 -and
            [Native]::OptionButton($byPointing)[3] -eq 1
    }
    Save-Screen '19-single-click'
    Send-Keys '{ENTER}'
    Check 'the app remembers the single click' {
        (Get-ItemProperty $own).SingleClick -eq 1 -and (Get-ItemProperty $own).UnderlineAsBrowser -eq 0
    }
    Point-Item 'Zulu'
    Save-Screen '19-pointed-at'
    foreach ($view in @(7, 'tiles'), @(8, 'content'), @(6, 'details')) {
        Send-Keys "^+$($view[0])"
        Start-Sleep 1
        Point-Item 'Zulu'
        Point-Item 'events.log'
        Save-Screen "19-pointed-at-in-$($view[1])"
    }
    Send-Keys '{HOME}' # Zulu may be out of sight
    Point-Item 'Zulu'
    Send-Keys '{F2}'
    Send-Keys 'Zulu 2{ENTER}'
    Check 'pointing at an item selects it' { Test-Path "$folder\Zulu 2" }
    Send-Keys '^z'
    Check 'undo that rename' { Test-Path "$folder\Zulu" }
    [Native]::keybd_event(0x11, 0, 0, [UIntPtr]::Zero)
    Click-Item 'Alpha'
    [Native]::keybd_event(0x11, 0, 2, [UIntPtr]::Zero)
    Check 'Ctrl and a click opens nothing' { Find-Item 'one.txt' }
    Click-Item 'Alpha'
    Check 'a single click opens a folder' { Find-Item 'Inner' }
    Send-Keys '%{UP}'
    Check 'and back up' { Find-Item 'one.txt' }
    # The second click lands on what the first one opened.
    $row = Find-Item 'Alpha'
    [Native]::SetCursorPos($row.Left + 40, $row.Top + $row.Height / 2) | Out-Null
    foreach ($click in 1, 2) {
        [Native]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero)
        [Native]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero)
        Start-Sleep -Milliseconds 100
    }
    Start-Sleep 1
    Check 'a double click opens it only once' { Find-Item 'Inner' }
    Save-Screen '19-double-clicked'
    Send-Keys '%{UP}'
    Open-Options 'General'
    Click-OptionButton $byBrowser
    Send-Keys '{ENTER}'
    Point-Item 'Zulu'
    Save-Screen '19-all-underlined'
    foreach ($view in @(7, 'tiles'), @(8, 'content'), @(2, 'large-icons'), @(6, 'details')) {
        Send-Keys "^+$($view[0])"
        Start-Sleep 1
        Save-Screen "19-underlined-$($view[1])"
    }
    Open-Options 'General'
    Click-OptionButton '&Double-click to open an item (single-click to select)'
    Send-Keys '{ENTER}'
    Send-Keys '^+7'
    Start-Sleep 1
    Point-Item 'Zulu'
    Point-Item 'events.log'
    Save-Screen '19-pointed-at-with-double-click'
    Send-Keys '^+6'
    Start-Sleep 1
    Click-Item 'page.html'
    Check 'a click only selects again' {
        (Find-Item 'one.txt') -and -not (Get-Process msedge -ErrorAction SilentlyContinue |
            Where-Object MainWindowTitle -like '*page*')
    }
    Check 'and File Explorer still has its own clicks' {
        $now = (Get-ItemProperty $explorerKey).ShellState
        "$explorers" -eq "$(if ($now) { [BitConverter]::ToString($now) })"
    }
    Send-Keys '{HOME}' # to Alpha
    Send-Keys '{ENTER}'
    Check 'Enter opens it' { Find-Item 'Inner' }
    Save-Screen '5-inner-folder'

    # The Home page. Windows lists recent files that are gone, but the app leaves them out.
    Send-Keys '%{UP}'
    Set-Content "$folder\gone.txt" 'x'
    foreach ($name in 'gone.txt', 'picture.png', 'one.txt') {
        [Native]::AddRecent("$folder\$name")
        Start-Sleep 2
    }
    Remove-Item "$folder\gone.txt"
    $x, $y = [Native]::RootRow($app.MainWindowHandle, 'Home')
    Click-At $x $y
    Check 'Home is in the navigation pane' { $app.Refresh(); $app.MainWindowTitle -like 'Home - *' }
    # The first link is under the line, which can't be picked.
    Click-At $x ($y + 32)
    Check 'a click on the line under Home does nothing' { $app.Refresh(); $app.MainWindowTitle -like 'Home - *' }
    Click-At $x $y
    Send-Keys '{DOWN}{ENTER}'
    Check 'the arrow keys go over the line' { $app.Refresh(); $app.MainWindowTitle -like '*Desktop - *' }
    Send-Keys '{UP}{ENTER}'
    Check 'both ways' { $app.Refresh(); $app.MainWindowTitle -like 'Home - *' }
    Check 'it has the Quick access folders' {
        $names = [Native]::Tiles($app.MainWindowHandle).Name
        $names -contains 'Documents' -and $names -contains 'Downloads'
    }
    Check 'and the recent files, the latest first' {
        $names = @([Native]::Rows($app.MainWindowHandle).Name)
        $names[0] -eq 'one.txt' -and $names[1] -eq 'picture.png' -and $names -notcontains 'gone.txt'
    }
    Write-Host "      $([Native]::Tiles($app.MainWindowHandle).Name -join ', ') / $([Native]::Rows($app.MainWindowHandle).Name -join ', ')"
    Start-Sleep 1
    Save-Screen '20-home'
    [Native]::AddRecent("$folder\page.html")
    Check 'a file that is used appears there' { @([Native]::Rows($app.MainWindowHandle).Name)[0] -eq 'page.html' }

    foreach ($recent in $true, $false) {
        $what = if ($recent) { 'Recent' } else { 'Quick access' }
        $x, $y = [Native]::HomeHeading($app.MainWindowHandle, $recent)
        Click-At $x $y
        Check "a click on $what closes it" {
            if ($recent) { -not [Native]::HasList($app.MainWindowHandle) }
            else { -not [Native]::Tiles($app.MainWindowHandle) }
        }
        Save-Screen "20-home-without-$($what -replace '\W+', '-')"
        Click-At $x $y
        Check "and another opens $what" {
            [Native]::HasList($app.MainWindowHandle) -and [Native]::Tiles($app.MainWindowHandle)
        }
    }

    function Click-Tile([string] $name, [switch] $Right) {
        $tile = [Native]::Tiles($app.MainWindowHandle) | Where-Object Name -eq $name | Select-Object -First 1
        if (-not $tile) { throw "$name is not on the Home page" }
        Click-At ($tile.Left + 60) ($tile.Top + $tile.Height / 2) -Right:$Right
    }
    # Off the tiles: a tooltip is a window of its own, which Refresh takes for the app's.
    function Leave-Tile {
        [Native]::SetCursorPos(5, 5) | Out-Null
        Start-Sleep 1
    }
    Click-Tile 'Documents'
    Start-Sleep 1
    Save-Screen '20-home-tile-selected'
    Leave-Tile
    Send-Keys '{ENTER}'
    Check 'a tile opens its folder' { $app.Refresh(); $app.MainWindowTitle -like '*Documents - *' }
    Check 'without the tiles' { -not [Native]::Tiles($app.MainWindowHandle) }
    Start-Sleep 1
    Save-Screen '20-left-home'
    Send-Keys '%{LEFT}'
    Check 'Back returns to Home' {
        $app.Refresh()
        $app.MainWindowTitle -like 'Home - *' -and (Find-Item 'one.txt')
    }
    Click-Tile 'Downloads' -Right
    Check-MenuIcons 'a tile on Home'
    Send-Keys '{ESC}'
    Leave-Tile

    Click-Item 'one.txt'
    Send-Keys '{F2}'
    Send-Keys '^a'
    Send-Keys 'used.txt{ENTER}'
    Check 'rename a recent file' { (Test-Path "$folder\used.txt") -and (Find-Item 'used.txt') }
    Start-Sleep 3
    Check 'it stays on the list' { (Find-Item 'used.txt') -and -not (Find-Item 'one.txt') }
    Send-Keys '^z'
    Check 'undo that rename on Home' { (Test-Path "$folder\one.txt") -and (Find-Item 'one.txt') }
    Start-Sleep 2
    Click-Item 'page.html'
    Send-Keys '{DELETE}'
    if (-not (Wait-For { -not (Test-Path "$folder\page.html") } 3)) { Send-Keys '{ENTER}' }
    Check 'delete a recent file' { -not (Test-Path "$folder\page.html") -and -not (Find-Item 'page.html') }
    Send-Keys '^z'
    # Windows itself takes a deleted file off the list, and doesn't put it back.
    Check 'and undo that' { Test-Path "$folder\page.html" }
    $listed = (New-Object -ComObject Shell.Application).NameSpace('shell:::{679f85cb-0220-4080-b29b-5540cc05aab6}').Items()
    Write-Host "      Windows lists: $(@($listed | ForEach-Object Path) -join ', ')"
    Start-Sleep 1
    Click-Item 'picture.png' -Right
    Check-MenuIcons 'a recent file'
    Click-Menu 'Open file location'
    Check 'a recent file leads to its folder' {
        $app.Refresh()
        $app.MainWindowTitle -like '*rsfe-test-*' -and (Find-Item 'Alpha')
    }
    Leave-Tile
    Send-Keys '^+2'
    Send-Keys '{END}'
    Send-Keys '%{LEFT}'
    Check 'Home again' { $app.Refresh(); $app.MainWindowTitle -like 'Home - *' }
    Check 'with the recent files in sight' {
        $row = Find-Item 'one.txt'
        $x, $y = [Native]::HomeHeading($app.MainWindowHandle, $true)
        $row.Top -gt $y -and $row.Top -lt $y + 200
    }
    Click-Button 'View'
    Check 'Home has two views' {
        (Find-MenuItem 'Tiles') -and (Find-MenuItem 'Content') -and -not (Find-MenuItem 'Details')
    }
    Save-Screen '20-home-view-menu'
    Send-Keys '{ESC}'
    Save-Screen '20-home-from-large-icons'
    Send-Keys '%{RIGHT}'
    Check 'the folder still has its own view' { Test-Thumbnail }
    Save-Screen '20-folder-with-its-view'
    Send-Keys '^+6'
    Send-Keys '%{LEFT}'
    # The folders are beside each other in tiles, and under each other in content.
    function Test-Rows {
        $tiles = @([Native]::Tiles($app.MainWindowHandle))
        $tiles.Count -gt 3 -and @($tiles.Left | Sort-Object -Unique).Count -eq 1
    }
    Click-Button 'View'
    Click-Menu 'Content'
    Check 'Home in the content view has rows' { Test-Rows }
    Start-Sleep 1
    Save-Screen '20-home-content'
    $rows = [Native]::Tiles($app.MainWindowHandle)
    Write-Host "      $(($rows | ForEach-Object { "$($_.Name) $($_.Left),$($_.Top) $($_.Width)x$($_.Height)" }) -join '; ')"
    Click-Tile 'Pictures'
    Start-Sleep 1
    Save-Screen '20-home-content-selected'
    Leave-Tile
    Send-Keys '{DOWN}{UP}{ENTER}'
    Check 'a row opens its folder' { $app.Refresh(); $app.MainWindowTitle -like '*Pictures - *' }
    Send-Keys '%{LEFT}'
    Check 'Home is still in the content view' { $app.Refresh(); $app.MainWindowTitle -like 'Home - *' -and (Test-Rows) }
    Send-Keys '^+7'
    Check 'and goes back to tiles' { [Native]::Tiles($app.MainWindowHandle) -and -not (Test-Rows) }
    Start-Sleep 1
    Save-Screen '20-home-tiles-again'
    Send-Keys '^f'
    Send-Keys 'zzznone{ENTER}'
    Check 'a search on Home is of This PC' {
        $app.Refresh()
        $app.MainWindowTitle -like 'zzznone - Search Results in This PC*'
    }
    Send-Keys '%{LEFT}'
    Check 'and Back returns from it' { $app.Refresh(); $app.MainWindowTitle -like 'Home - *' }

    # Privacy, which isn't shared with File Explorer.
    function Get-Recent { @([Native]::Rows($app.MainWindowHandle).Name) }
    function Get-Shown { "$((Get-ItemProperty $explorerKey).ShowRecent) $((Get-ItemProperty $explorerKey).ShowFrequent)" }
    $explorers = Get-Shown
    $recentBox = 'Show &recently used files'
    $oftenBox = 'Show &frequently used folders'
    Open-Options 'General'
    Check 'recent files and folders used often are shown at first' {
        [Native]::OptionButton($recentBox)[3] -eq 1 -and [Native]::OptionButton($oftenBox)[3] -eq 1
    }
    Save-Screen '22-privacy'
    Click-OptionButton $recentBox
    Click-OptionButton $oftenBox
    Send-Keys '{ENTER}'
    Check 'the app remembers not to show them' {
        (Get-ItemProperty $own).ShowRecent -eq 0 -and (Get-ItemProperty $own).ShowFrequent -eq 0
    }
    Check 'Home is then without recent files' {
        -not [Native]::HasList($app.MainWindowHandle) -and [Native]::Tiles($app.MainWindowHandle).Name -contains 'Documents'
    }
    Save-Screen '22-home-without-recent-files'
    Open-Options 'General'
    Click-OptionButton $recentBox
    Click-OptionButton $oftenBox
    Send-Keys '{ENTER}'
    Check 'and has them again' { (Get-Recent) -contains 'one.txt' }
    Open-Options 'General'
    Click-OptionButton '&Clear'
    Check 'Clear empties the recent files at once' {
        [Native]::HasList($app.MainWindowHandle) -and -not (Get-Recent) -and [Native]::OptionButton('&Clear')
    }
    Save-Screen '22-cleared'
    Send-Keys '{ESC}'
    Check 'so are the folders used often' {
        [Native]::Tiles($app.MainWindowHandle).Name -notcontains (Split-Path -Leaf $folder)
    }
    Check 'the pinned folders stay' { [Native]::Tiles($app.MainWindowHandle).Name -contains 'Documents' }
    Check 'File Explorer keeps its own choices' { (Get-Shown) -eq $explorers }
    Check 'its lists, which are the same, are cleared too' {
        $shell = (New-Object -ComObject Shell.Application).Namespace('shell:::{679f85cb-0220-4080-b29b-5540cc05aab6}')
        $paths = @($shell.Items() | ForEach-Object Path)
        $paths.Count -and -not ($paths -like "$folder*")
    }
    Start-Sleep 2
    [Native]::AddRecent("$folder\picture.png")
    Check 'a file used after that is shown, alone' { "$(Get-Recent)" -eq 'picture.png' }
    Save-Screen '22-used-after-clearing'

    $name = [System.IO.Path]::GetFileNameWithoutExtension($Exe)
    # What it opens to.
    function Check-Start([string] $title) {
        $new = Start-Process $Exe -PassThru
        Check "it opens to $title" { $new.Refresh(); $new.MainWindowTitle -like "$title - *" }
        Save-Screen "21-opened-to-$($title -replace '\W+', '-')"
        $new | Stop-Process
        [Native]::SetForegroundWindow($app.MainWindowHandle) | Out-Null
        Start-Sleep 1
    }
    Send-Keys '^+8'
    Check-Start 'Home'
    Send-Keys '^+7'
    Open-Options 'General'
    Send-Keys '%o'
    Send-Keys 't'
    Save-Screen '21-options-this-pc'
    Send-Keys '{ENTER}'
    Check 'the app remembers to open to This PC' { (Get-ItemProperty $own).StartAtHome -eq 0 }
    Check-Start 'This PC'
    $x, $y = [Native]::RootRow($app.MainWindowHandle, 'Home')
    Click-At $x $y -Right
    Click-Menu 'Open in new window'
    Check 'Home opens in a new window all the same' {
        Get-Process $name | Where-Object { $_.Id -ne $app.Id -and $_.MainWindowTitle -like 'Home - *' }
    }
    Get-Process $name | Where-Object Id -ne $app.Id | Stop-Process
    [Native]::SetForegroundWindow($app.MainWindowHandle) | Out-Null

    $app.Refresh()
    Check 'still running' { -not $app.HasExited }
} catch {
    $script:failed++
    Add-Result ':x: Stopped' "$_ (the tests after this didn't run)"
    throw
} finally {
    # The table on the run's summary page.
    if ($env:GITHUB_STEP_SUMMARY) {
        $table = @('## App tests on Windows', '',
            "$script:passed passed, $script:failed failed", '',
            "The program is $((Get-Item $Exe).Length) bytes.", '',
            '| Result | Test |', '| --- | --- |') + $script:report
        [System.IO.File]::AppendAllText($env:GITHUB_STEP_SUMMARY, ($table -join "`n") + "`n")
    }
    if ($app) {
        if (-not $app.HasExited) {
            $app.Kill()
        } else {
            Write-Host ('The app stopped by itself, with exit code 0x{0:X8}' -f $app.ExitCode)
            Get-Content $complaints | Write-Host
            Start-Sleep 5
            Get-WinEvent -FilterHashtable @{ LogName = 'Application'; Id = 1000, 1001 } -MaxEvents 3 -ErrorAction SilentlyContinue |
                ForEach-Object { Write-Host $_.Message }
        }
        $app.WaitForExit(5000) | Out-Null
    }
    Remove-Item -Recurse -Force $folder -ErrorAction SilentlyContinue
    Remove-Cloud
    Remove-Item $fakeLinux -ErrorAction SilentlyContinue
    if (-not $hadLinuxKey -and -not (Get-ChildItem $linuxKey -ErrorAction SilentlyContinue)) { Remove-Item $linuxKey -ErrorAction SilentlyContinue }
    foreach ($name in $settings) { Set-Setting $name $before[$name] }
    Set-Setting 'FullPath' $fullPathBefore 'CabinetState'
}

Write-Host "The program is $((Get-Item $Exe).Length) bytes"
Write-Host "$script:failed failed"
exit [int]($script:failed -gt 0)
