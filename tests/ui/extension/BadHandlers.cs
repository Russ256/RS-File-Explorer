// Property handlers, which tell Windows what is in the files of a program, that do what the worst of
// them do. The UI test has Windows use them for two types of file.
using System;
using System.IO;
using System.Runtime.InteropServices;
using System.Threading;

static class Handlers {
    // Tells the test which process one was loaded into.
    public static void Note(string name) {
        string folder = Path.GetDirectoryName(new Uri(typeof(Handlers).Assembly.CodeBase).LocalPath);
        File.WriteAllText(Path.Combine(folder, name), Environment.CommandLine);
    }
}

[ComVisible(true), Guid("3D0D5B0F-5C0E-4F53-8E0B-6E5E2B1A7C01"), ClassInterface(ClassInterfaceType.None)]
public class Crasher {
    public Crasher() {
        Handlers.Note("crashed.txt");
        Environment.FailFast("As the UI test asks");
    }
}

[ComVisible(true), Guid("3D0D5B0F-5C0E-4F53-8E0B-6E5E2B1A7C02"), ClassInterface(ClassInterfaceType.None)]
public class Hanger {
    public Hanger() {
        Handlers.Note("hung.txt");
        Thread.Sleep(Timeout.Infinite);
    }
}
