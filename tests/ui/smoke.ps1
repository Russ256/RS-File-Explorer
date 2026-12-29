# Runs the app in a folder of its own, uses it as a person would, and checks
# the disk and the window after each step. Needs a desktop and Windows PowerShell,
# and takes over the mouse and keyboard while it runs.
param(
    [Parameter(Mandatory)] [string] $Exe,
    [Parameter(Mandatory)] [string] $Shots,
    # Also writes the pictures to the log, for a reader that can't download them.
    [switch] $LogShots,
    # Which of the files in the parts folder to run, separated by commas. Each starts and ends with the
    # app showing the test folder, except home, which is last, so any of them can be left out.
    [string] $Parts = 'files,shortcuts,replace,linux,cloud,menus,extensions,search,tabs,taskbar,settings,folders,clicks,network,details,home'
)

$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms, System.Drawing, Accessibility, UIAutomationClient, UIAutomationTypes
Add-Type -ReferencedAssemblies Accessibility -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Runtime.InteropServices.ComTypes;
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
    // Whether the mouse shows that something is about to open. The app is asked, as Windows would when
    // the mouse moves, as what Windows says of the cursor isn't always right on the test machine.
    public static bool IsStarting(IntPtr main) {
        return SendMessageW(main, 0x20 /* WM_SETCURSOR */, IntPtr.Zero, (IntPtr) 0x02000001 /* moved, HTCLIENT */) != IntPtr.Zero;
    }
    [DllImport("user32.dll")] public static extern void keybd_event(byte key, byte scan, uint flags, UIntPtr extra);
    [DllImport("user32.dll")] public static extern void mouse_event(uint flags, uint x, uint y, uint data, UIntPtr extra);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr window);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc each, IntPtr data);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr window);
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr window, out RECT rect);
    [DllImport("user32.dll")] static extern IntPtr SendMessageW(IntPtr window, uint message, IntPtr w, IntPtr l);
    [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr window, uint message, IntPtr w, IntPtr l);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern int GetClassNameW(IntPtr window, StringBuilder name, int size);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern IntPtr FindWindowExW(IntPtr parent, IntPtr after, string kind, string title);
    [DllImport("oleacc.dll")]
    static extern int AccessibleObjectFromWindow(IntPtr window, uint part, ref Guid kind,
        [MarshalAs(UnmanagedType.Interface)] out IAccessible found);

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern IntPtr SendMessageW(IntPtr window, uint message, IntPtr size, StringBuilder text);

    [DllImport("kernel32.dll")] static extern bool QueryProcessCycleTime(IntPtr process, out ulong cycles);
    [DllImport("user32.dll")]
    static extern IntPtr SendMessageTimeoutW(IntPtr window, uint message, IntPtr w, IntPtr l, uint flags, uint wait, out IntPtr result);

    [DllImport("ole32.dll")]
    static extern int OleGetClipboard([MarshalAs(UnmanagedType.Interface)] out IDataObject data);
    [DllImport("ole32.dll")] static extern void ReleaseStgMedium(ref STGMEDIUM medium);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int RegisterClipboardFormatW(string name);
    [DllImport("kernel32.dll")] static extern IntPtr GlobalLock(IntPtr memory);
    [DllImport("kernel32.dll")] static extern bool GlobalUnlock(IntPtr memory);

    // What a paste is to do: 2 to move, and 1 or 5 to copy. 0 if the clipboard doesn't say. .NET's own
    // Clipboard can't be asked: items in a ZIP file have this, but don't list it.
    public static int ClipboardEffect() {
        IDataObject data;
        if (OleGetClipboard(out data) < 0) return 0;
        FORMATETC format = new FORMATETC();
        format.cfFormat = (short)RegisterClipboardFormatW("Preferred DropEffect");
        format.dwAspect = DVASPECT.DVASPECT_CONTENT;
        format.lindex = -1;
        format.tymed = TYMED.TYMED_HGLOBAL;
        STGMEDIUM medium;
        try { data.GetData(ref format, out medium); } catch (COMException) { return 0; }
        int effect = Marshal.ReadInt32(GlobalLock(medium.unionmember));
        GlobalUnlock(medium.unionmember);
        ReleaseStgMedium(ref medium);
        return effect;
    }

    // Windows takes the keyboard from the app for a moment during a file operation, even if it shows
    // nothing. Keys typed then are lost.
    static bool BetweenWindows(IntPtr main) {
        IntPtr front = GetForegroundWindow();
        if (front == IntPtr.Zero || !IsWindowVisible(front)) return true;
        if (front != main) return false;
        GUITHREADINFO info = new GUITHREADINFO();
        info.Size = Marshal.SizeOf(info);
        GetGUIThreadInfo(GetWindowThreadProcessId(main, IntPtr.Zero), ref info);
        return info.Focus == IntPtr.Zero || !IsWindowEnabled(main);
    }

    // Waits until the app has answered a message, has the keyboard and then used next to no processor time for a
    // while, or for the longest time given. Both are in milliseconds.
    public static void WaitQuiet(IntPtr process, IntPtr main, int quiet, int longest) {
        System.Diagnostics.Stopwatch time = System.Diagnostics.Stopwatch.StartNew();
        long since = 0;
        ulong last, now;
        QueryProcessCycleTime(process, out last);
        while (time.ElapsedMilliseconds < longest) {
            IntPtr result;
            SendMessageTimeoutW(main, 0 /* WM_NULL */, IntPtr.Zero, IntPtr.Zero, 0, (uint)longest, out result);
            System.Threading.Thread.Sleep(15);
            QueryProcessCycleTime(process, out now);
            // About a millisecond of work.
            if (now - last > 3000000 || BetweenWindows(main)) since = time.ElapsedMilliseconds;
            else if (time.ElapsedMilliseconds - since >= quiet) return;
            last = now;
        }
    }

    [DllImport("user32.dll", EntryPoint = "SystemParametersInfoW")]
    static extern bool GetParameter(uint action, uint number, out int value, uint how);
    [DllImport("user32.dll", EntryPoint = "SystemParametersInfoW")]
    static extern bool SetParameter(uint action, uint number, IntPtr value, uint how);

    // Turns the fading of menus and the like on or off, and says whether it was on.
    public static bool Effects(bool on) {
        int before;
        GetParameter(0x103E /* SPI_GETUIEFFECTS */, 0, out before, 0);
        SetParameter(0x103F /* SPI_SETUIEFFECTS */, 0, (IntPtr)(on ? 1 : 0), 0);
        return before != 0;
    }

    // Has menus fade in, as they do on most computers, or not. Effects has to be on too.
    // Returns whether they did.
    public static bool MenuFade(bool on) {
        int before;
        GetParameter(0x1002 /* SPI_GETMENUANIMATION */, 0, out before, 0);
        SetParameter(0x1003 /* SPI_SETMENUANIMATION */, 0, (IntPtr)(on ? 1 : 0), 0);
        if (on) SetParameter(0x1013 /* SPI_SETMENUFADE */, 0, (IntPtr)1, 0);
        return before != 0;
    }

    [DllImport("user32.dll")] static extern int GetDisplayConfigBufferSizes(uint which, out uint paths, out uint modes);
    [DllImport("user32.dll")]
    static extern int QueryDisplayConfig(uint which, ref uint paths, byte[] path, ref uint modes, byte[] mode, IntPtr topology);
    [DllImport("user32.dll")] static extern int DisplayConfigGetDeviceInfo(byte[] request);
    [DllImport("user32.dll")] static extern int DisplayConfigSetDeviceInfo(byte[] request);
    // -4 has this thread see real pixels whatever the scaling. Returns what it had before.
    [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);

    // Sets the scaling of the screen as the Settings app does, through requests that aren't
    // documented: 0 is 100%, 1 is 125% and so on. Returns whether Windows took it.
    public static bool ScaleScreen(int step) {
        uint paths, modes;
        if (GetDisplayConfigBufferSizes(2 /* QDC_ONLY_ACTIVE_PATHS */, out paths, out modes) != 0) return false;
        byte[] path = new byte[72 * paths], mode = new byte[64 * modes];
        if (QueryDisplayConfig(2, ref paths, path, ref modes, mode, IntPtr.Zero) != 0) return false;
        // The steps are counted from the scaling that Windows recommends.
        byte[] get = ScaleRequest(-3, 32, path);
        if (DisplayConfigGetDeviceInfo(get) != 0) return false;
        byte[] set = ScaleRequest(-4, 24, path);
        BitConverter.GetBytes(step + BitConverter.ToInt32(get, 20)).CopyTo(set, 20);
        return DisplayConfigSetDeviceInfo(set) == 0;
    }
    static byte[] ScaleRequest(int type, int size, byte[] path) {
        byte[] request = new byte[size];
        BitConverter.GetBytes(type).CopyTo(request, 0);
        BitConverter.GetBytes(size).CopyTo(request, 4);
        Array.Copy(path, 0, request, 8, 12); // the graphics card and the screen
        return request;
    }

    // Whether a name is being typed in the list.
    public static bool Naming(IntPtr main) {
        if (IsWindowVisible(SendMessageW(List(main), 0x1018 /* LVM_GETEDITCONTROL */, IntPtr.Zero, IntPtr.Zero))) return true;
        IntPtr tree = FindWindowExW(main, IntPtr.Zero, "SysTreeView32", null);
        return IsWindowVisible(SendMessageW(tree, 0x110F /* TVM_GETEDITCONTROL */, IntPtr.Zero, IntPtr.Zero));
    }

    [StructLayout(LayoutKind.Sequential)] struct GUITHREADINFO {
        public int Size, Flags;
        public IntPtr Active, Focus, Capture, MenuOwner, MoveSize, Caret;
        public RECT CaretPlace;
    }
    [DllImport("user32.dll")] static extern bool GetGUIThreadInfo(uint thread, ref GUITHREADINFO info);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr window, IntPtr process);
    [DllImport("user32.dll")] static extern IntPtr GetParent(IntPtr window);

    static string Class(IntPtr window) {
        StringBuilder name = new StringBuilder(64);
        GetClassNameW(window, name, name.Capacity);
        return name.ToString();
    }

    // Which of the app's windows has the keyboard, for the log when a test fails.
    public static string Keyboard(IntPtr main) {
        GUITHREADINFO info = new GUITHREADINFO();
        info.Size = Marshal.SizeOf(info);
        GetGUIThreadInfo(GetWindowThreadProcessId(main, IntPtr.Zero), ref info);
        return "focus: " + Class(info.Focus) + ", active: " + Class(info.Active) + ", in front: "
            + Class(GetForegroundWindow()) + ", main window enabled: " + IsWindowEnabled(main);
    }

    // Whether the app's shortcuts work: the keyboard is in a list, the tree or the window itself,
    // and not in a box or dialog.
    public static bool TakesShortcuts(IntPtr main) {
        GUITHREADINFO info = new GUITHREADINFO();
        info.Size = Marshal.SizeOf(info);
        return GetGUIThreadInfo(GetWindowThreadProcessId(main, IntPtr.Zero), ref info) && IsWindowEnabled(main)
            && GetForegroundWindow() == main
            && (info.Focus == main || ((GetParent(info.Focus) == main || GetParent(info.Focus) == Page(main)) && Class(info.Focus) != "Edit"));
    }

    // Whether a name was typed in the list or the tree and the renaming hasn't finished. The
    // control forgets the box for it before then, but the box keeps the focus.
    public static bool Renaming(IntPtr main) {
        IntPtr tree = FindWindowExW(main, IntPtr.Zero, "SysTreeView32", null);
        GUITHREADINFO info = new GUITHREADINFO();
        info.Size = Marshal.SizeOf(info);
        if (GetGUIThreadInfo(GetWindowThreadProcessId(main, IntPtr.Zero), ref info) && info.Focus != IntPtr.Zero) {
            IntPtr parent = GetParent(info.Focus);
            if (parent == tree || parent == List(main)) return true;
        }
        return SendMessageW(List(main), 0x1018, IntPtr.Zero, IntPtr.Zero) != IntPtr.Zero
            || SendMessageW(tree, 0x110F /* TVM_GETEDITCONTROL */, IntPtr.Zero, IntPtr.Zero) != IntPtr.Zero;
    }

    // The app's title, whatever other window it has at the moment, such as a tooltip.
    public static string Title(IntPtr main) {
        StringBuilder text = new StringBuilder(500);
        SendMessageW(main, 0x000D /* WM_GETTEXT */, (IntPtr)text.Capacity, text);
        return text.ToString();
    }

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

    // Closes a message box of another program. Does nothing if it isn't open.
    public static void CloseBox(string title) {
        IntPtr box = FindWindowExW(IntPtr.Zero, IntPtr.Zero, "#32770", title);
        if (box != IntPtr.Zero) PostMessageW(box, 0x0010 /* WM_CLOSE */, IntPtr.Zero, IntPtr.Zero);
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

    // The contents pane, which holds the lists.
    static IntPtr Page(IntPtr main) {
        return FindWindowExW(main, IntPtr.Zero, "RsFileExplorerPage", null);
    }

    // Where the contents pane of a process' window is, once the window is on the screen. Asks the
    // window nothing, so it doesn't wait for the app.
    public static int[] OpenedPage(int process) {
        IntPtr found = IntPtr.Zero;
        EnumWindows(delegate(IntPtr window, IntPtr data) {
            IntPtr owner = Marshal.AllocHGlobal(4);
            GetWindowThreadProcessId(window, owner);
            bool its = Marshal.ReadInt32(owner) == process;
            Marshal.FreeHGlobal(owner);
            if (its && IsWindowVisible(window) && Class(window) == "RsFileExplorerWindow") found = window;
            return found == IntPtr.Zero;
        }, IntPtr.Zero);
        if (found == IntPtr.Zero) return null;
        RECT rect;
        GetWindowRect(Page(found), out rect);
        return new int[] { rect.Left, rect.Top };
    }

    // The bar above Network, with what it says, and the cross that closes it. None if it isn't there.
    public static Part[] Notice(IntPtr main) {
        List<Part> parts = new List<Part>();
        IntPtr part = IntPtr.Zero;
        while ((part = FindWindowExW(main, part, "Button", null)) != IntPtr.Zero) {
            if (!IsWindowVisible(part)) continue;
            StringBuilder text = new StringBuilder(500);
            SendMessageW(part, 0x000D /* WM_GETTEXT */, (IntPtr)text.Capacity, text);
            RECT rect;
            GetWindowRect(part, out rect);
            Part found = new Part();
            found.Name = text.ToString();
            found.Left = rect.Left;
            found.Top = rect.Top;
            found.Width = rect.Right - rect.Left;
            found.Height = rect.Bottom - rect.Top;
            parts.Add(found);
        }
        return parts.ToArray();
    }

    static IntPtr List(IntPtr main) {
        return FindWindowExW(Page(main), IntPtr.Zero, "SysListView32", null);
    }

    // The first item in sight in the details view, the one that the keyboard is on (-1 if none), how
    // many are selected and how many there are.
    public static int[] ListPlace(IntPtr main) {
        IntPtr list = List(main);
        return new int[] {
            (int) SendMessageW(list, 0x1027 /* LVM_GETTOPINDEX */, IntPtr.Zero, IntPtr.Zero),
            (int) SendMessageW(list, 0x100C /* LVM_GETNEXTITEM */, (IntPtr) (-1), (IntPtr) 1 /* LVNI_FOCUSED */),
            (int) SendMessageW(list, 0x1032 /* LVM_GETSELECTEDCOUNT */, IntPtr.Zero, IntPtr.Zero),
            (int) SendMessageW(list, 0x1004 /* LVM_GETITEMCOUNT */, IntPtr.Zero, IntPtr.Zero)
        };
    }

    // Gives the list a key as if the app had the keyboard, whatever has it.
    public static void PostKey(IntPtr main, int key) {
        PostMessageW(List(main), 0x100 /* WM_KEYDOWN */, (IntPtr) key, (IntPtr) 1);
    }

    public static Part[] Rows(IntPtr main) {
        List<Part> parts = new List<Part>();
        AddParts(List(main), parts);
        return parts.ToArray();
    }

    // The Quick access folders on the Home page, which are in a list of their own. None elsewhere.
    static IntPtr TileList(IntPtr main) {
        return FindWindowExW(Page(main), IntPtr.Zero, "SysListView32", "Quick access");
    }

    public static Part[] Tiles(IntPtr main) {
        List<Part> parts = new List<Part>();
        if (IsWindowVisible(TileList(main))) AddParts(TileList(main), parts);
        return parts.ToArray();
    }

    public static bool HasList(IntPtr main) {
        return IsWindowVisible(List(main));
    }

    [DllImport("user32.dll")] static extern int GetWindowLongW(IntPtr window, int index);
    [DllImport("user32.dll")] static extern int GetScrollPos(IntPtr window, int bar);
    [DllImport("user32.dll")] static extern bool MoveWindow(IntPtr window, int x, int y, int w, int h, bool draw);

    // Which of the contents pane and its lists have a scroll bar, up and down or across.
    public static string ScrollBars(IntPtr main) {
        List<string> having = new List<string>();
        string[] names = { "page", "list", "tiles" };
        IntPtr[] windows = { Page(main), List(main), TileList(main) };
        for (int i = 0; i < windows.Length; i++)
            if (IsWindowVisible(windows[i]) && (GetWindowLongW(windows[i], -16) & 0x300000) != 0) having.Add(names[i]);
        return String.Join(" ", having.ToArray());
    }

    // How far down the Home page is scrolled.
    public static int Scrolled(IntPtr main) {
        return GetScrollPos(Page(main), 1);
    }

    // Moves the window and changes its size.
    public static void PutWindow(IntPtr main, int x, int y, int w, int h) { MoveWindow(main, x, y, w, h, true); }

    // Makes the window this tall, and returns how tall it was.
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr window, int how);
    [DllImport("user32.dll")] static extern bool IsIconic(IntPtr window);
    // Shows the window again when Windows has minimized it, which it does a moment after it was told.
    public static bool Restore(IntPtr main) { return IsIconic(main) && ShowWindow(main, 9 /* SW_RESTORE */); }

    public static int SetHeight(IntPtr main, int height) {
        RECT rect;
        GetWindowRect(main, out rect);
        MoveWindow(main, rect.Left, rect.Top, rect.Right - rect.Left, height, true);
        return rect.Bottom - rect.Top;
    }

    // The arrow of one of the two headings of the Home page, which are above the lists: that of
    // Quick access or that of the files.
    public static int[] HomeHeading(IntPtr main, bool files) {
        RECT rect;
        GetWindowRect(files ? List(main) : TileList(main), out rect);
        return new int[] { rect.Left - 10, rect.Top - 22 };
    }

    // The middle of the Recent button in the second heading, or of the Favourites one.
    public static int[] HomeButton(IntPtr main, bool favourites) {
        RECT rect;
        GetWindowRect(List(main), out rect);
        return new int[] { rect.Left + (favourites ? 153 : 48), rect.Top - 22 };
    }

    [DllImport("shell32.dll", CharSet = CharSet.Unicode)]
    static extern void SHAddToRecentDocs(uint kind, string path);
    public static void AddRecent(string path) { SHAddToRecentDocs(3, path); }

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)] struct SHELLEXECUTEINFO {
        public int Size;
        public uint Mask;
        public IntPtr Window;
        public string Verb, File, Parameters, Directory;
        public int Show;
        public IntPtr Instance, List;
        public string Class;
        public IntPtr ClassKey;
        public uint HotKey;
        public IntPtr Icon, Process;
    }
    [DllImport("shell32.dll", CharSet = CharSet.Unicode)] static extern bool ShellExecuteExW(ref SHELLEXECUTEINFO info);
    [DllImport("shell32.dll", CharSet = CharSet.Unicode)] static extern IntPtr ILCreateFromPathW(string path);
    [DllImport("shell32.dll")] static extern void ILFree(IntPtr list);

    // File Explorer's own command, which makes a file a favourite or takes it off.
    public static bool ToggleFavourite(string path) {
        SHELLEXECUTEINFO info = new SHELLEXECUTEINFO();
        info.Size = Marshal.SizeOf(info);
        info.Mask = 0x4 | 0x1 | 0x100 | 0x400; // SEE_MASK_IDLIST, _CLASSNAME, _NOASYNC and _FLAG_NO_UI
        info.Verb = "pintohomefile";
        info.Class = "*";
        info.List = ILCreateFromPathW(path);
        // Without an item it would change something else.
        if (info.List == IntPtr.Zero) return false;
        info.Show = 1;
        bool done = ShellExecuteExW(ref info);
        ILFree(info.List);
        return done;
    }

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

    // The first text on the status bar, which says so while a search is going on.
    public static string Status(IntPtr main) {
        List<Part> parts = new List<Part>();
        AddParts(FindWindowExW(main, IntPtr.Zero, "msctls_statusbar32", null), parts);
        return parts.Count > 0 ? parts[0].Name : "";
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

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern int GetMenuStringW(IntPtr menu, int item, StringBuilder text, int size, int flags);

    // The texts of the open menu's items as the app gave them, with any shortcut after a tab.
    public static string[] MenuTexts() {
        List<string> texts = new List<string>();
        IntPtr window = FindWindowExW(IntPtr.Zero, IntPtr.Zero, "#32768", null);
        IntPtr menu = SendMessageW(window, 0x01E1 /* MN_GETHMENU */, IntPtr.Zero, IntPtr.Zero);
        for (int i = 0; i < GetMenuItemCount(menu); i++) {
            StringBuilder text = new StringBuilder(256);
            GetMenuStringW(menu, i, text, text.Capacity, 0x400); // MF_BYPOSITION
            texts.Add(text.ToString());
        }
        return texts.ToArray();
    }

    // The window with the letters that pick the items, on badges beside the open menu. It is cut
    // to their shape.
    [DllImport("user32.dll")] static extern int GetWindowRgn(IntPtr window, IntPtr region);
    [DllImport("gdi32.dll")] static extern IntPtr CreateRectRgn(int left, int top, int right, int bottom);
    [DllImport("gdi32.dll")] static extern bool PtInRegion(IntPtr region, int x, int y);
    [DllImport("gdi32.dll")] static extern bool DeleteObject(IntPtr thing);

    static IntPtr Badges() {
        IntPtr window = FindWindowExW(IntPtr.Zero, IntPtr.Zero, "RsFileExplorerMenuKeys", null);
        return window != IntPtr.Zero && IsWindowVisible(window) ? window : IntPtr.Zero;
    }

    public static bool HasBadges() { return Badges() != IntPtr.Zero; }

    // Whether there is a badge at a point on the screen.
    public static bool BadgeAt(int x, int y) {
        IntPtr window = Badges();
        if (window == IntPtr.Zero) return false;
        RECT place;
        GetWindowRect(window, out place);
        IntPtr region = CreateRectRgn(0, 0, 0, 0);
        GetWindowRgn(window, region);
        bool found = PtInRegion(region, x - place.Left, y - place.Top);
        DeleteObject(region);
        return found;
    }

    // The middle of the Name heading of the list.
    public static int[] Heading(IntPtr main) {
        RECT rect;
        GetWindowRect(List(main), out rect);
        return new int[] { rect.Left + 60, rect.Top + 12 };
    }

    // The empty space after the last of the list's headings.
    public static int[] AfterHeadings(IntPtr main) {
        RECT rect;
        GetWindowRect(List(main), out rect);
        return new int[] { rect.Right - 30, rect.Top + 12 };
    }

    // How wide a column of the list is, by its index in the control.
    // 0 for icons, 1 for details, 2 for small icons and 3 for the list.
    public static int View(IntPtr main) {
        return (int)SendMessageW(List(main), 0x108F /* LVM_GETVIEW */, IntPtr.Zero, IntPtr.Zero);
    }

    public static int ColumnWidth(IntPtr main, int index) {
        return (int)SendMessageW(List(main), 0x101D /* LVM_GETCOLUMNWIDTH */, (IntPtr)index, IntPtr.Zero);
    }
    public static void SetColumnWidth(IntPtr main, int index, int width) {
        SendMessageW(List(main), 0x101E /* LVM_SETCOLUMNWIDTH */, (IntPtr)index, (IntPtr)width);
    }

    // "This PC" in the address bar, for a folder on a drive, and the arrow after it.
    public static int[] ThisPC(IntPtr main) {
        int[] start = StartArrow(main);
        return new int[] { start[0] + 35, start[1] };
    }
    public static int[] ThisPCArrow(IntPtr main) {
        int[] start = StartArrow(main);
        return new int[] { start[0] + 70, start[1] };
    }

    // The arrow after the drive in the address bar, for a folder in it at 100% scaling.
    public static int[] DriveArrow(IntPtr main) {
        RECT rect;
        GetWindowRect(main, out rect);
        return new int[] { rect.Left + 364, rect.Top + 58 };
    }

    // The arrow between the icon at the start of the address bar and the path.
    public static int[] StartArrow(IntPtr main) {
        int[] icon = AddressIcon(main);
        return new int[] { icon[0] + 33, icon[1] + 8 };
    }

    // The buttons that the toolbars draw themselves, which have only an icon: Back to Refresh, Cut
    // to Delete and See more.
    public static Part[] IconButtons(IntPtr main) {
        List<Part> parts = new List<Part>();
        IntPtr bar = IntPtr.Zero;
        while ((bar = FindWindowExW(main, bar, "ToolbarWindow32", null)) != IntPtr.Zero) {
            IAccessible all = Accessible(bar);
            // The one with only the Details button.
            if (all.accChildCount < 4) continue;
            int[] places = all.accChildCount < 10 ? new int[] { 1, 2, 3, 4 } : new int[] { 3, 4, 5, 6, 7, 15 };
            foreach (int place in places) {
                Part part = new Part();
                all.accLocation(out part.Left, out part.Top, out part.Width, out part.Height, place);
                parts.Add(part);
            }
        }
        return parts.ToArray();
    }

    static Part Place(IntPtr window) {
        RECT rect;
        GetWindowRect(window, out rect);
        Part place = new Part();
        place.Left = rect.Left;
        place.Top = rect.Top;
        place.Width = rect.Right - rect.Left;
        place.Height = rect.Bottom - rect.Top;
        return place;
    }

    // The Details button, at the right of the lower toolbar's row.
    public static Part DetailsToggle(IntPtr main) {
        IntPtr bar = IntPtr.Zero;
        while ((bar = FindWindowExW(main, bar, "ToolbarWindow32", null)) != IntPtr.Zero)
            if ((int)SendMessageW(bar, 0x418 /* TB_BUTTONCOUNT */, IntPtr.Zero, IntPtr.Zero) == 1) return Place(bar);
        return null;
    }

    // The details pane, with its lines of text for a name, or null if it is hidden.
    public static Part DetailsPane(IntPtr main) {
        IntPtr pane = FindWindowExW(main, IntPtr.Zero, "RsFileExplorerDetails", null);
        if (!IsWindowVisible(pane)) return null;
        StringBuilder text = new StringBuilder(4000);
        SendMessageW(pane, 0x000D /* WM_GETTEXT */, (IntPtr)text.Capacity, text);
        Part found = Place(pane);
        found.Name = text.ToString();
        return found;
    }

    // One of the buttons in it, or null if it isn't there.
    public static Part DetailsButton(IntPtr main, string name) {
        IntPtr pane = FindWindowExW(main, IntPtr.Zero, "RsFileExplorerDetails", null);
        IntPtr button = FindWindowExW(pane, IntPtr.Zero, "Button", name);
        return IsWindowVisible(button) ? Place(button) : null;
    }

    // Tells the toolbars that the theme changed, as Windows does.
    public static void ChangeTheme(IntPtr main) {
        IntPtr bar = IntPtr.Zero;
        while ((bar = FindWindowExW(main, bar, "ToolbarWindow32", null)) != IntPtr.Zero)
            SendMessageW(bar, 0x31A /* WM_THEMECHANGED */, IntPtr.Zero, IntPtr.Zero);
    }

    // The top left corner of the icon at the start of the address bar, at 100% scaling.
    public static int[] AddressIcon(IntPtr main) {
        RECT rect;
        GetWindowRect(main, out rect);
        return new int[] { rect.Left + 165, rect.Top + 50 };
    }

    // The tabs in the title bar, where they are on the screen. The one in front is the ActiveTab.
    static IntPtr TabStrip(IntPtr main) {
        return FindWindowExW(main, IntPtr.Zero, "SysTabControl32", null);
    }
    public static Part[] Tabs(IntPtr main) {
        List<Part> parts = new List<Part>();
        AddParts(TabStrip(main), parts);
        return parts.ToArray();
    }
    public static int ActiveTab(IntPtr main) {
        return (int)SendMessageW(TabStrip(main), 0x130B /* TCM_GETCURSEL */, IntPtr.Zero, IntPtr.Zero);
    }

    // The window's place, and its buttons to minimize, maximize and close it as Windows tells the mouse.
    public static Part Window(IntPtr main) { return Place(main); }
    public static int HitTest(IntPtr main, int x, int y) {
        return (int)SendMessageW(main, 0x84 /* WM_NCHITTEST */, IntPtr.Zero, (IntPtr)((y << 16) | (x & 0xFFFF)));
    }
    public static bool IsMaximized(IntPtr main) { return IsZoomed(main); }
    [DllImport("user32.dll")] static extern bool IsZoomed(IntPtr window);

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

    // Whether the branch of an item in the navigation pane is open.
    public static bool IsOpen(IntPtr main, string name) {
        IntPtr tree = FindWindowExW(main, IntPtr.Zero, "SysTreeView32", null);
        IntPtr item = FindBranch(tree, Accessible(tree), name);
        // TVM_GETITEMSTATE, TVIS_EXPANDED
        return item != IntPtr.Zero && ((int)SendMessageW(tree, 0x1127, item, (IntPtr)0x20) & 0x20) != 0;
    }

    // The names of the items in the branch of an item in the navigation pane, but not in theirs.
    // Looks under This PC only: Windows adds a link with the same name to Quick access for a folder
    // that is used often, and that has no branch.
    public static string[] Branch(IntPtr main, string name) {
        IntPtr tree = FindWindowExW(main, IntPtr.Zero, "SysTreeView32", null);
        IAccessible all = Accessible(tree);
        List<Part> parts = new List<Part>();
        IntPtr item = FindBranch(tree, all, name);
        if (item != IntPtr.Zero) item = SendMessageW(tree, 0x110A, (IntPtr)4 /* TVGN_CHILD */, item);
        for (; item != IntPtr.Zero; item = SendMessageW(tree, 0x110A, (IntPtr)1 /* TVGN_NEXT */, item))
            AddPart(all, (int)SendMessageW(tree, 0x112B /* TVM_MAPHTREEITEMTOACCID */, item, IntPtr.Zero), parts);
        return parts.ConvertAll(part => part.Name).ToArray();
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

    static void ShowRow(IntPtr tree, IAccessible all, IntPtr item, string name) {
        item = FindRow(tree, all, item, name);
        if (item != IntPtr.Zero) SendMessageW(tree, 0x1114, IntPtr.Zero, item);
    }

    // An item that can have a branch: one under This PC, if there is one with this name. Windows puts
    // folders that are used often, as the test folder is, among the Quick access links above it.
    static IntPtr FindBranch(IntPtr tree, IAccessible all, string name) {
        IntPtr first = SendMessageW(tree, 0x110A, IntPtr.Zero, IntPtr.Zero);
        IntPtr drives = FindRow(tree, all, first, "This PC");
        IntPtr found = IntPtr.Zero;
        if (drives != IntPtr.Zero) found = FindRow(tree, all, SendMessageW(tree, 0x110A, (IntPtr)4, drives), name);
        return found != IntPtr.Zero ? found : FindRow(tree, all, first, name);
    }

    static IntPtr FindRow(IntPtr tree, IAccessible all, IntPtr item, string name) {
        for (; item != IntPtr.Zero; item = SendMessageW(tree, 0x110A, (IntPtr)1, item)) {
            List<Part> row = new List<Part>();
            AddPart(all, (int)SendMessageW(tree, 0x112B, item, IntPtr.Zero), row);
            if (row.Count > 0 && string.Equals(row[0].Name, name, StringComparison.OrdinalIgnoreCase)) return item;
            IntPtr inside = FindRow(tree, all, SendMessageW(tree, 0x110A, (IntPtr)4, item), name);
            if (inside != IntPtr.Zero) return inside;
        }
        return IntPtr.Zero;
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

# Waits until the app has done what it was told to, as far as can be seen from outside: it has used
# no processor time for $quiet milliseconds. A second is the most.
function Wait-Quiet([int] $quiet = 100) {
    if ($app -and -not $app.HasExited) { [Native]::WaitQuiet($app.Handle, $app.MainWindowHandle, $quiet, 1000) }
}

# Puts the app in front again, after another program was.
function Focus-App {
    Wait-For {
        [Native]::SetForegroundWindow($app.MainWindowHandle) | Out-Null
        [Native]::GetForegroundWindow() -eq $app.MainWindowHandle
    } 3 | Out-Null
    Wait-Quiet
}

# Waits up to $seconds for the condition to hold. If it didn't at once, the app may still be busy.
function Wait-For([scriptblock] $condition, [int] $seconds = 8) {
    $end = (Get-Date).AddSeconds($seconds)
    $waited = $false
    do {
        # A window that closes while it is being asked something gives an error.
        $problem = $null
        try { $holds = & $condition } catch { $holds = $false; $problem = $_ }
        if ($holds) {
            if ($waited) { Wait-Quiet 200 }
            return $true
        }
        $waited = $true
        Start-Sleep -Milliseconds 50
    } while ((Get-Date) -lt $end)
    if ($problem) { Write-Host "      $problem" }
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
        Write-Host "      $([Native]::Keyboard($app.MainWindowHandle))"
        $script:failed++
        Add-Result ':x: Failed' $what
        Save-Screen ('fail-' + ($what -replace '\W+', '-'))
    }
}

# How large the icon in the middle of the details pane's grey band is: the longer of its sides.
function Get-DetailsIconSize {
    $pane = [Native]::DetailsPane($app.MainWindowHandle)
    if (-not $pane) { return 0 }
    $picture = New-Object System.Drawing.Bitmap 140, 140
    $canvas = [System.Drawing.Graphics]::FromImage($picture)
    $canvas.CopyFromScreen($pane.Left + $pane.Width / 2 - 70, $pane.Top + 40, 0, 0, $picture.Size)
    $band = $picture.GetPixel(0, 0)
    $dots = foreach ($x in 0..139) {
        foreach ($y in 0..139) { if ($picture.GetPixel($x, $y) -ne $band) { [pscustomobject] @{ X = $x; Y = $y } } }
    }
    $canvas.Dispose()
    $picture.Dispose()
    if (-not $dots) { return 0 }
    $x, $y = ($dots | Measure-Object X, Y -Minimum -Maximum)
    1 + [Math]::Max($x.Maximum - $x.Minimum, $y.Maximum - $y.Minimum)
}

function Find-Item([string] $name) {
    [Native]::Rows($app.MainWindowHandle) | Where-Object Name -eq $name | Select-Object -First 1
}

$script:lastClick = @{ X = -100; Y = -100; Time = [System.Diagnostics.Stopwatch]::StartNew() }

# Waits if a click here would make a double click with the one before.
function Avoid-DoubleClick([int] $x, [int] $y) {
    $last = $script:lastClick
    if ([Math]::Abs($x - $last.X) -lt 10 -and [Math]::Abs($y - $last.Y) -lt 10) {
        $left = [System.Windows.Forms.SystemInformation]::DoubleClickTime + 100 - $last.Time.ElapsedMilliseconds
        if ($left -gt 0) { Start-Sleep -Milliseconds $left }
    }
}

function Click-At([int] $x, [int] $y, [switch] $Right) {
    $down, $up = if ($Right) { 8, 16 } else { 2, 4 }
    [Native]::SetCursorPos($x, $y) | Out-Null
    Start-Sleep -Milliseconds 30
    Avoid-DoubleClick $x $y
    [Native]::mouse_event($down, 0, 0, 0, [UIntPtr]::Zero)
    [Native]::mouse_event($up, 0, 0, 0, [UIntPtr]::Zero)
    $script:lastClick = @{ X = $x; Y = $y; Time = [System.Diagnostics.Stopwatch]::StartNew() }
    Wait-Quiet
}

function Find-InTree([string] $name) {
    [Native]::TreeRows($app.MainWindowHandle) | Where-Object Name -eq $name | Select-Object -First 1
}

# Scrolls to an item in the navigation pane that isn't in sight.
function Show-InTree([string] $name) {
    if ([Native]::InSight($app.MainWindowHandle, (Find-InTree $name))) { return }
    # Windows scrolls back to an item that was clicked once that can't become a double click any more.
    $left = [System.Windows.Forms.SystemInformation]::DoubleClickTime + 100 - $script:lastClick.Time.ElapsedMilliseconds
    if ($left -gt 0) { Start-Sleep -Milliseconds $left }
    [Native]::ShowRow($app.MainWindowHandle, $name)
}

function Click-InTree([string] $name, [switch] $Right) {
    if (-not (Wait-For { Find-InTree $name })) {
        Save-Screen 'missing-in-tree'
        throw "$name is not in the tree, only: $([Native]::TreeRows($app.MainWindowHandle).Name -join ', ')"
    }
    # The app scrolls the tree itself when something above the rows changes, which can be just now.
    Wait-For {
        Show-InTree $name
        Wait-Quiet
        $script:row = Find-InTree $name
        [Native]::InSight($app.MainWindowHandle, $script:row)
    } 3 | Out-Null
    $row = $script:row
    Click-At ($row.Left + $row.Width / 2) ($row.Top + $row.Height / 2) -Right:$Right
}

function Click-Item([string] $name, [switch] $Right) {
    if (-not (Wait-For { Find-Item $name })) {
        Save-Screen 'missing-row'
        throw "$name is not in the list"
    }
    # A change on the disk a moment ago may still be moving the rows.
    if (-not (Wait-For {
        $before = Find-Item $name
        Start-Sleep -Milliseconds 50
        $script:row = Find-Item $name
        $before -and $script:row -and $before.Top -eq $script:row.Top -and $before.Left -eq $script:row.Left
    })) { throw "$name doesn't stay in one place" }
    $row = $script:row
    Click-At ($row.Left + 40) ($row.Top + $row.Height / 2) -Right:$Right
}

# Points at an item, and waits for as long as it takes to select it that way.
function Point-Item([string] $name) {
    $row = Find-Item $name
    [Native]::SetCursorPos($row.Left + 40, $row.Top + $row.Height / 2) | Out-Null
    [Native]::mouse_event(1, 1, 0, 0, [UIntPtr]::Zero) # a move, which windows notice
    Start-Sleep -Milliseconds ([System.Windows.Forms.SystemInformation]::MouseHoverTime + 300)
    Wait-Quiet
}

# Waits until a new item's name can be typed, or one that F2 was pressed on.
function Wait-Naming {
    if (-not (Wait-For { [Native]::Naming($app.MainWindowHandle) })) { throw 'No name can be typed' }
}

# Waits until the search has finished and all that it found is listed.
function Wait-Search {
    if (-not (Wait-For { "$([Native]::Status($app.MainWindowHandle))" -match '^\s*\d+ item' })) {
        throw "The search doesn't end: $([Native]::Status($app.MainWindowHandle))"
    }
}

# Drags one item in the list onto another, or with $InTree onto one in the navigation pane, with the
# rest of what is selected. $keys are held when it is dropped, such as 0x12 for Alt.
function Drag-Item([string] $name, [string] $onto, [string] $shot = '13-dragging', [switch] $InTree, [switch] $Right, [byte[]] $keys = @()) {
    if ($InTree) {
        # With some rows around it, as a drag near the edge scrolls the tree.
        $names = @([Native]::TreeRows($app.MainWindowHandle).Name)
        $place = [array]::IndexOf($names, $onto)
        foreach ($beside in ($place - 3), ($place + 3), $place) {
            $beside = [Math]::Max(0, [Math]::Min($names.Count - 1, $beside))
            if ($names[$beside]) { [Native]::ShowRow($app.MainWindowHandle, $names[$beside]) }
        }
        Wait-Quiet
    }
    $to = if ($InTree) { Find-InTree $onto } else { Find-Item $onto }
    Drag-ItemTo $name ($to.Left + 40) ($to.Top + $to.Height / 2) $shot -Right:$Right -keys $keys
}

function Drag-ItemTo([string] $name, [int] $toX, [int] $toY, [string] $shot, [switch] $Right, [byte[]] $keys = @()) {
    $from = Find-Item $name
    $x, $y = ($from.Left + 40), ($from.Top + $from.Height / 2)
    $dx, $dy = ($toX - $x), ($toY - $y)
    $down, $up = if ($Right) { 8, 16 } else { 2, 4 }
    [Native]::SetCursorPos($x, $y) | Out-Null
    Start-Sleep -Milliseconds 100
    Avoid-DoubleClick $x $y
    [Native]::mouse_event($down, 0, 0, 0, [UIntPtr]::Zero)
    try {
        foreach ($step in 1..10) {
            Start-Sleep -Milliseconds 50
            [Native]::SetCursorPos($x + $dx * $step / 10, $y + $dy * $step / 10) | Out-Null
        }
        foreach ($key in $keys) { [Native]::keybd_event($key, 0, 0, [UIntPtr]::Zero) }
        Start-Sleep -Milliseconds 300
        Save-Screen $shot
    } finally {
        [Native]::mouse_event($up, 0, 0, 0, [UIntPtr]::Zero)
        Start-Sleep -Milliseconds 100
        foreach ($key in $keys) { [Native]::keybd_event($key, 0, 2, [UIntPtr]::Zero) }
    }
    Wait-Quiet
}

# Presses the mouse at the first of some points, moves it to each of the others and lets go at the last.
# Rests at each for $rest milliseconds. A picture is taken before letting go.
function Drag-Through([int[][]] $points, [string] $shot, [int] $rest = 100) {
    $x, $y = $points[0]
    [Native]::SetCursorPos($x, $y) | Out-Null
    Start-Sleep -Milliseconds 100
    Avoid-DoubleClick $x $y
    [Native]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero)
    try {
        foreach ($point in $points | Select-Object -Skip 1) {
            foreach ($step in 1..8) {
                Start-Sleep -Milliseconds 30
                [Native]::SetCursorPos($x + ($point[0] - $x) * $step / 8, $y + ($point[1] - $y) * $step / 8) | Out-Null
            }
            $x, $y = $point
            Start-Sleep -Milliseconds $rest
        }
        if ($shot) { Save-Screen $shot }
    } finally {
        [Native]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero)
    }
    Wait-Quiet
}

# The middle of the first tab with a name.
function Get-TabPlace([string] $name, $main = $app.MainWindowHandle) {
    $tab = [Native]::Tabs($main) | Where-Object Name -eq $name | Select-Object -First 1
    if (-not $tab) { throw "No tab $name, only: $([Native]::Tabs($main).Name -join ', ')" }
    [int] ($tab.Left + $tab.Width / 2), [int] ($tab.Top + $tab.Height / 2)
}
function Get-TabNames($main = $app.MainWindowHandle) { [Native]::Tabs($main).Name -join ', ' }
function Click-Tab([string] $name, [switch] $Right) {
    $x, $y = Get-TabPlace $name
    Click-At $x $y -Right:$Right
}

# Clicks with the middle button.
function Click-Middle([int] $x, [int] $y) {
    [Native]::SetCursorPos($x, $y) | Out-Null
    Start-Sleep -Milliseconds 30
    [Native]::mouse_event(0x20, 0, 0, 0, [UIntPtr]::Zero)
    [Native]::mouse_event(0x40, 0, 0, 0, [UIntPtr]::Zero)
    Wait-Quiet
}

# What the icon at the start of the address bar looks like, or what is $right pixels after it, at
# 100% scaling: the numbers of the dark ones of its 16 by 16 pixels. Empty if there is none.
function Get-AddressIcon([int] $right = 0) {
    $x, $y = [Native]::AddressIcon($app.MainWindowHandle)
    Get-IconAt ($x + $right) $y
}
# The same for the icon on the tab in front. The one in the address bar is a pixel to the right of
# where it is looked for, so this one is too.
function Get-TabIcon {
    $main = $app.MainWindowHandle
    $tab = [Native]::Tabs($main)[[Native]::ActiveTab($main)]
    Get-IconAt ($tab.Left + 9) ($tab.Top + ($tab.Height - 16) / 2)
}
function Get-IconAt([int] $x, [int] $y) {
    $icon = New-Object System.Drawing.Bitmap 16, 16
    $canvas = [System.Drawing.Graphics]::FromImage($icon)
    $canvas.CopyFromScreen($x, $y, 0, 0, $icon.Size)
    $dark = foreach ($i in 0..255) {
        if ($icon.GetPixel($i % 16, [Math]::Floor($i / 16)).GetBrightness() -lt 0.6) { $i }
    }
    $canvas.Dispose()
    $icon.Dispose()
    "$dark"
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

# What is on the menu, without the row of buttons, whose name starts with a no-break space.
function Get-Names { @([Native]::MenuItems().Name | Where-Object { $_ -and $_[0] -ne [char] 0xA0 }) }

# Clicks an item of an open menu, or opens its submenu.
function Click-Menu([string] $name) {
    if (-not (Wait-For { Find-MenuItem $name } 4)) {
        Save-Screen 'missing-menu-item'
        throw "No $name on the menu, only: $([Native]::MenuItems().Name -join ', ')"
    }
    $item = Find-MenuItem $name
    Click-At ($item.Left + $item.Width / 2) ($item.Top + $item.Height / 2)
}

# Whether what is on the clipboard was cut, not copied.
function Test-Cut { [Native]::ClipboardEffect() -eq 2 }

# Waits until something that was told to be deleted is gone, and says yes if Windows asks first.
function Confirm-Delete([scriptblock] $gone, [string] $shot) {
    if (-not (Wait-For $gone 3)) {
        Save-Screen $shot
        Send-Keys '{ENTER}'
    }
}

# The buttons on the right-click menu that is open. They are one item to Windows,
# whose name starts with a no-break space and has all of theirs.
function Get-MenuButtons {
    $row = [Native]::MenuItems() | Where-Object { $_.Name[0] -eq [char] 0xA0 } | Select-Object -First 1
    if (-not $row) { return }
    $labels = $row.Name.Trim() -split ', '
    $width = [Math]::Min(56, [Math]::Floor($row.Width / $labels.Count))
    foreach ($i in 0..($labels.Count - 1)) {
        [pscustomobject] @{
            Name = $labels[$i]; Left = $row.Left + $i * $width; Top = $row.Top
            Width = $width; Height = $row.Height; RowRight = $row.Left + $row.Width
        }
    }
}

function Click-MenuButton([string] $name) {
    if (-not (Wait-For { (Get-MenuButtons).Name -contains $name } 4)) {
        Save-Screen 'missing-menu-button'
        throw "No $name button on the menu, only: $((Get-MenuButtons).Name -join ', ')"
    }
    $button = Get-MenuButtons | Where-Object Name -eq $name
    Click-At ($button.Left + $button.Width / 2) ($button.Top + $button.Height / 2)
}

# Whether every button of the open menu is drawn: there is something dark in the middle of it.
function Test-MenuButtons {
    $buttons = @(Get-MenuButtons)
    foreach ($button in $buttons) {
        $picture = New-Object System.Drawing.Bitmap 20, $button.Height
        $canvas = [System.Drawing.Graphics]::FromImage($picture)
        $canvas.CopyFromScreen($button.Left + $button.Width / 2 - 10, $button.Top, 0, 0, $picture.Size)
        # The icon, and the label under it. The item's own text, which mustn't show, is between.
        foreach ($part in (12..20), (38..46)) {
            $dark = $false
            foreach ($y in $part) {
                foreach ($x in 0..19) {
                    if ($picture.GetPixel($x, $y).GetBrightness() -lt 0.6) { $dark = $true }
                }
            }
            if (-not $dark) { return $false }
        }
    }
    $buttons.Count -gt 0
}

# The space above the first button's icon and under its label, to the edge of the menu or the line
# beside the row, in pixels at 100% scaling. Cut has no letter that goes under the line.
function Get-MenuButtonSpace {
    $button = @(Get-MenuButtons)[0]
    $picture = New-Object System.Drawing.Bitmap 20, ($button.Height + 24)
    $canvas = [System.Drawing.Graphics]::FromImage($picture)
    $canvas.CopyFromScreen($button.Left + $button.Width / 2 - 10, $button.Top - 12, 0, 0, $picture.Size)
    # How dark the darkest pixel is, from the top down.
    $rows = foreach ($y in 0..($picture.Height - 1)) {
        (0..19 | ForEach-Object { $picture.GetPixel($_, $y).GetBrightness() } | Measure-Object -Minimum).Minimum
    }
    $drawn = @(12..($rows.Count - 13) | Where-Object { $rows[$_] -lt 0.6 })
    $above, $below = ($drawn[0] - 1), ($drawn[-1] + 1)
    while ($above -gt 0 -and $rows[$above] -gt 0.93) { $above-- }
    while ($below -lt $rows.Count -and $rows[$below] -gt 0.93) { $below++ }
    ($drawn[0] - $above - 1), ($below - $drawn[-1] - 1)
}

# Whether there is an upright line between each two buttons: grey, and nothing beside it.
function Test-MenuButtonBars {
    foreach ($button in Get-MenuButtons | Select-Object -Skip 1) {
        $picture = New-Object System.Drawing.Bitmap 5, 1
        $canvas = [System.Drawing.Graphics]::FromImage($picture)
        $canvas.CopyFromScreen($button.Left - 2, $button.Top + 25, 0, 0, $picture.Size)
        $shades = 0..4 | ForEach-Object { $picture.GetPixel($_, 0).GetBrightness() }
        if ($shades[2] -gt 0.9 -or $shades[1] -lt 0.95 -or $shades[3] -lt 0.95) { return $false }
    }
    $true
}

# Checks that the items of the open menu and submenu are as tall as those of all the others,
# and takes a picture.
$script:itemHeight = 0
function Check-MenuSpacing([string] $what) {
    Check "the items are spaced alike on the menu of $what" {
        # But not the row of buttons.
        $heights = @(([Native]::MenuItems() | Where-Object { $_.Name[0] -ne [char] 0xA0 }).Height | Sort-Object -Unique)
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

# Whether the icon beside an item of the open menu that can't be picked is grey, on the menu's own
# background and not on a block of another colour. If Windows had greyed it too, which gives a black
# block on some PCs, it would be fainter.
function Test-GreyIcon([string] $name) {
    $item = Find-MenuItem $name
    if (-not $item) { return $false }
    # The icon is in a square at the start, and the text comes after it.
    $picture = New-Object System.Drawing.Bitmap $item.Height, $item.Height
    $canvas = [System.Drawing.Graphics]::FromImage($picture)
    $canvas.CopyFromScreen($item.Left, $item.Top, 0, 0, $picture.Size)
    $back = $picture.GetPixel(1, [int] ($item.Height / 2))
    $same = 0
    # Without the type, the smallest would be rounded to a whole number.
    [double] $least = 1
    foreach ($x in 0..($picture.Width - 1)) {
        foreach ($y in 0..($picture.Height - 1)) {
            $color = $picture.GetPixel($x, $y)
            if ($color -eq $back) { $same++ }
            $least = [Math]::Min($least, $color.GetBrightness())
        }
    }
    $canvas.Dispose()
    $picture.Dispose()
    $share = $same / ($item.Height * $item.Height)
    $script:grey = "background $([int] (100 * $share))%, darkest $([int] (100 * $least))%"
    $back.GetBrightness() -gt 0.9 -and $share -gt 0.6 -and $least -gt 0.6 -and $least -lt 0.85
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
        Wait-Quiet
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

# Checks what a new window opens to.
function Check-Start([string] $title, [string] $shot = "21-opened-to-$($title -replace '\W+', '-')") {
    $new = Start-Process $Exe -PassThru
    Check "it opens to $title" { $new.Refresh(); $new.MainWindowTitle -like "$title - *" }
    Start-Sleep -Milliseconds 300
    Save-Screen $shot
    $new | Stop-Process
    Focus-App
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

# How many pixels wide the test picture is where it is shown.
function Get-PictureWidth {
    $item = Find-Item 'picture.png'
    if (-not $item) { return 0 }
    $row = New-Object System.Drawing.Bitmap $item.Width, 1
    $canvas = [System.Drawing.Graphics]::FromImage($row)
    # Above the middle, as the name is at the bottom.
    $canvas.CopyFromScreen($item.Left, [int]($item.Top + $item.Height * 0.4), 0, 0, $row.Size)
    $orange = 0..($row.Width - 1) | Where-Object {
        $color = $row.GetPixel($_, 0)
        $color.R -gt 200 -and $color.G -lt 120 -and $color.B -lt 60
    }
    $canvas.Dispose()
    $row.Dispose()
    @($orange).Count
}

# How wide the icon on each of the toolbars' buttons is, and the buttons themselves, in pixels:
# "icon/button" for Back to Refresh, Cut to Delete and See more.
function Get-ButtonIcons {
    $widths = foreach ($button in [Native]::IconButtons($app.MainWindowHandle)) {
        $picture = New-Object System.Drawing.Bitmap $button.Width, $button.Height
        $canvas = [System.Drawing.Graphics]::FromImage($picture)
        $canvas.CopyFromScreen($button.Left, $button.Top, 0, 0, $picture.Size)
        $back = $picture.GetPixel(2, 2).GetBrightness()
        $columns = foreach ($x in 0..($picture.Width - 1)) {
            foreach ($y in 0..($picture.Height - 1)) {
                if ([Math]::Abs($picture.GetPixel($x, $y).GetBrightness() - $back) -gt 0.1) { $x; break }
            }
        }
        $canvas.Dispose()
        $picture.Dispose()
        $icon = if ($columns) { @($columns)[-1] - @($columns)[0] + 1 } else { 0 }
        "$icon/$($button.Width)"
    }
    "$widths"
}

# Whether the toolbars' buttons are as wide as they should be at a scaling, and show whole icons.
# With the wrong font a button has a dot instead.
function Test-ButtonIcons([double] $scale) {
    $script:icons = Get-ButtonIcons
    $wrong = foreach ($button in $script:icons -split ' ') {
        $icon, $width = [int[]] ($button -split '/')
        # 34 and 40 at 100%. Half a pixel is rounded up.
        $right = 34, 40 | ForEach-Object { [Math]::Floor($_ * $scale + 0.5) }
        if ($icon -lt 12 * $scale -or $width -notin $right) { $button }
    }
    -not $wrong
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
    # The keys that come next would be lost while Windows is still renaming.
    if ($keys -like '*{ENTER}') { Wait-For { -not [Native]::Renaming($app.MainWindowHandle) } | Out-Null }
    Wait-Quiet
}

# Undoes the last file operation, once the keyboard is where that works.
function Undo-Last {
    $time = [System.Diagnostics.Stopwatch]::StartNew()
    $state = [Native]::Keyboard($app.MainWindowHandle)
    if (-not (Wait-For { [Native]::TakesShortcuts($app.MainWindowHandle) })) {
        throw "Can't type Ctrl+Z, $([Native]::Keyboard($app.MainWindowHandle))"
    }
    if ($time.ElapsedMilliseconds -gt 40) { Write-Host "      waited $($time.ElapsedMilliseconds) ms to undo, $state" }
    Send-Keys '^z'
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
New-Item -ItemType Directory "$folder\Zulu" | Out-Null
Set-Content "$folder\notes.txt" 'notes'
# Open with's submenu for a .log file is made by the app, and for a .txt file by Windows.
Set-Content "$folder\events.log" 'log'
Set-Content "$folder\tool.exe" ''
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
# Its processes are found by this name, and its own options are here.
$appName = [System.IO.Path]::GetFileNameWithoutExtension($Exe)
$own = 'HKCU:\Software\RS File Explorer'
# So that menus are there at once, for the clicks and the pictures.
$effectsBefore = [Native]::Effects($false)
try {
    # What it says if it panics is kept, to be shown if it stops by itself.
    $complaints = [System.IO.Path]::GetTempFileName()
    $app = Start-Process $Exe -ArgumentList $folder -PassThru -RedirectStandardError $complaints
    $null = $app.Handle # without this, its exit code can't be read later
    Check 'the window opens' { $app.Refresh(); $app.MainWindowHandle -ne 0 }
    Focus-App
    Check 'the folder is listed' { (Find-Item 'one.txt') -and (Find-Item 'Alpha') }
    Start-Sleep 1
    Save-Screen '1-start'

    foreach ($part in $Parts -split ',') {
        Write-Host "PART  $part"
        . "$PSScriptRoot\parts\$part.ps1"
    }

    $app.Refresh()
    Check 'still running' { -not $app.HasExited }
} catch {
    $script:failed++
    Add-Result ':x: Stopped' "$_ (the tests after this didn't run)"
    throw
} finally {
    [Native]::Effects($effectsBefore) | Out-Null
    # The table on the run's summary page.
    if ($env:GITHUB_STEP_SUMMARY) {
        $table = @("## App tests on Windows: $($Parts -replace ',', ', ')", '',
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
