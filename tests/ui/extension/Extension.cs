// The program of the package that parts/extensions.ps1 installs. Windows starts it when a
// right-click menu asks for its commands. What is picked is written to picked.txt beside it.
using System;
using System.IO;
using System.Runtime.InteropServices;
using System.Windows.Forms;

[ComImport, Guid("43826d1e-e718-42ee-bc55-a1e261c37bfe"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
public interface IShellItem {
    void BindToHandler();
    void GetParent();
    [return: MarshalAs(UnmanagedType.LPWStr)] string GetDisplayName(uint kind);
}

[ComImport, Guid("b63ea76d-1f85-456f-a19c-48159efa858b"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
public interface IShellItemArray {
    void BindToHandler();
    void GetPropertyStore();
    void GetPropertyDescriptionList();
    void GetAttributes();
    uint GetCount();
    IShellItem GetItemAt(uint index);
}

[ComImport, Guid("a88826f8-186f-4987-aade-ea0cef8fbfe8"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
public interface IEnumExplorerCommand {
    [PreserveSig] int Next(uint count, out IExplorerCommand command, IntPtr fetched);
    [PreserveSig] int Skip(uint count);
    [PreserveSig] int Reset();
    [PreserveSig] int Clone(out IEnumExplorerCommand copy);
}

[ComImport, Guid("a08ce4d0-fa25-44ab-b57c-c7b1c323e0b9"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
public interface IExplorerCommand {
    [PreserveSig] int GetTitle(IShellItemArray items, [MarshalAs(UnmanagedType.LPWStr)] out string title);
    [PreserveSig] int GetIcon(IShellItemArray items, [MarshalAs(UnmanagedType.LPWStr)] out string icon);
    [PreserveSig] int GetToolTip(IShellItemArray items, [MarshalAs(UnmanagedType.LPWStr)] out string tip);
    [PreserveSig] int GetCanonicalName(out Guid name);
    [PreserveSig] int GetState(IShellItemArray items, bool canBeSlow, out uint state);
    [PreserveSig] int Invoke(IShellItemArray items, IntPtr context);
    [PreserveSig] int GetFlags(out uint flags);
    [PreserveSig] int EnumSubCommands(out IEnumExplorerCommand commands);
}

[ComVisible(true), ClassInterface(ClassInterfaceType.None)]
public class Command : IExplorerCommand {
    const int NotImplemented = unchecked((int)0x80004001);
    readonly string title;
    readonly Command[] commands;
    public Command(string title, params Command[] commands) { this.title = title; this.commands = commands; }

    public int GetTitle(IShellItemArray items, out string text) { text = title; return 0; }
    public int GetIcon(IShellItemArray items, out string icon) { icon = "logo.png"; return 0; }
    public int GetToolTip(IShellItemArray items, out string tip) { tip = null; return NotImplemented; }
    public int GetCanonicalName(out Guid name) { name = Guid.Empty; return 0; }
    // Hidden for the file that is named so, and the one with a submenu for logs.
    public int GetState(IShellItemArray items, bool canBeSlow, out uint state) {
        string name = Name(items, 0);
        state = name.EndsWith("picture.png") || (commands.Length > 0 && name.EndsWith(".log")) ? 2u : 0u;
        return 0;
    }
    public int GetFlags(out uint flags) { flags = commands.Length > 0 ? 1u : 0u; return 0; }
    public int EnumSubCommands(out IEnumExplorerCommand list) {
        list = commands.Length > 0 ? new List(commands) : null;
        return list == null ? NotImplemented : 0;
    }
    public int Invoke(IShellItemArray items, IntPtr context) {
        string text = title + ":";
        for (uint i = 0; i < items.GetCount(); i++) text += " " + Name(items, i);
        File.WriteAllText(Path.Combine(AppDomain.CurrentDomain.BaseDirectory, "picked.txt"), text);
        return 0;
    }
    static string Name(IShellItemArray items, uint index) {
        try {
            return items.GetItemAt(index).GetDisplayName(0x80058000); // SIGDN_FILESYSPATH
        } catch (Exception) {
            // A computer in Network has none.
            return items.GetItemAt(index).GetDisplayName(0x80028000); // SIGDN_DESKTOPABSOLUTEPARSING
        }
    }
}

[ComVisible(true), ClassInterface(ClassInterfaceType.None)]
public class List : IEnumExplorerCommand {
    readonly Command[] commands;
    int next;
    public List(Command[] commands) { this.commands = commands; }
    public int Next(uint count, out IExplorerCommand command, IntPtr fetched) {
        command = next < commands.Length ? commands[next++] : null;
        if (fetched != IntPtr.Zero) Marshal.WriteInt32(fetched, command == null ? 0 : 1);
        return command == null ? 1 : 0;
    }
    public int Skip(uint count) { next += (int)count; return 0; }
    public int Reset() { next = 0; return 0; }
    public int Clone(out IEnumExplorerCommand copy) { copy = null; return unchecked((int)0x80004001); }
}

[ComVisible(true), ClassInterface(ClassInterfaceType.None), Guid("5f3b6f0a-0b0c-4d5e-9b1a-0c6f4a1e7d01")]
public class One : Command { public One() : base("Test command") { } }

[ComVisible(true), ClassInterface(ClassInterfaceType.None), Guid("5f3b6f0a-0b0c-4d5e-9b1a-0c6f4a1e7d02")]
public class Two : Command { public Two() : base("Test submenu", new Command("First"), new Command("Second")) { } }

static class Program {
    [STAThread] static void Main() {
        RegistrationServices services = new RegistrationServices();
        foreach (Type type in new Type[] { typeof(One), typeof(Two) })
            services.RegisterTypeForComClients(type, RegistrationClassContext.LocalServer, RegistrationConnectionType.MultipleUse);
        Application.Run();
    }
}
