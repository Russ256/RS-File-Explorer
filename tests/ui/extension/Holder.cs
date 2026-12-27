// A command of the older kind that never lets go of the process it is run in, as those of some
// programs do. The UI test puts it on the menu of files.
using System;
using System.IO;
using System.Runtime.InteropServices;

[ComImport, Guid("7F9185B0-CB92-43C5-80A9-92277A4F7B54"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
public interface IExecuteCommand {
    void SetKeyState(uint keys);
    void SetParameters([MarshalAs(UnmanagedType.LPWStr)] string parameters);
    void SetPosition(long point);
    void SetShowWindow(int show);
    void SetNoShowUI(int none);
    void SetDirectory([MarshalAs(UnmanagedType.LPWStr)] string folder);
    void Execute();
}

[ComImport, Guid("1CF2B120-547D-101B-8E65-08002B2BD119"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
public interface IObjectWithSelection {
    void SetSelection(IntPtr items);
    void GetSelection(ref Guid kind, out IntPtr items);
}

[ComVisible(true), Guid("5B0E6C1B-6F0D-4B0A-9C55-0D6B3C1D7E21"), ClassInterface(ClassInterfaceType.None)]
public class Holder : IExecuteCommand, IObjectWithSelection {
    [DllImport("shell32.dll")]
    static extern int SHGetInstanceExplorer(out IntPtr process);

    public void SetKeyState(uint keys) { }
    public void SetParameters(string parameters) { }
    public void SetPosition(long point) { }
    public void SetShowWindow(int show) { }
    public void SetNoShowUI(int none) { }
    public void SetDirectory(string folder) { }
    public void SetSelection(IntPtr items) { }
    public void GetSelection(ref Guid kind, out IntPtr items) {
        items = IntPtr.Zero;
        throw new NotImplementedException();
    }

    public void Execute() {
        IntPtr process; // It is never released.
        int result = SHGetInstanceExplorer(out process);
        string folder = Path.GetDirectoryName(new Uri(typeof(Holder).Assembly.CodeBase).LocalPath);
        File.WriteAllText(Path.Combine(folder, "held.txt"), result >= 0 && process != IntPtr.Zero ? "held" : "not held");
    }
}
