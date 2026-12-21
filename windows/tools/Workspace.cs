using System;
using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
using System.Windows;
using System.Windows.Interop;
using System.Windows.Threading;

namespace Glaze {
// A separate Win32 desktop on the user's interactive window station. Never change Winlogon,
// start/stop Explorer or switch away from a third party's desktop (including a lock screen).
sealed class Workspace : IDisposable {
    [StructLayout(LayoutKind.Sequential,CharSet=CharSet.Unicode)]
    struct Startup {
        public int size;
        public string reserved,desktop,title;
        public int x,y,w,h,cols,rows,fill,flags;
        public short show,padding;
        public IntPtr data,input,output,err;
    }
    [StructLayout(LayoutKind.Sequential)]
    struct Child { public IntPtr process,thread; public int pid,tid; }
    [DllImport("user32.dll",CharSet=CharSet.Unicode,SetLastError=true)]
    static extern IntPtr CreateDesktop(string name,IntPtr device,IntPtr mode,int flags,uint access,IntPtr security);
    [DllImport("user32.dll",CharSet=CharSet.Unicode,SetLastError=true)]
    static extern IntPtr OpenDesktop(string name,uint flags,bool inherit,uint access);
    [DllImport("user32.dll")] static extern IntPtr OpenInputDesktop(uint flags,bool inherit,uint access);
    [DllImport("user32.dll")] static extern bool CloseDesktop(IntPtr desktop);
    [DllImport("user32.dll",SetLastError=true)] static extern bool SwitchDesktop(IntPtr desktop);
    [DllImport("user32.dll")] static extern IntPtr GetThreadDesktop(uint tid);
    [DllImport("kernel32.dll")] static extern uint GetCurrentThreadId();
    [DllImport("user32.dll",CharSet=CharSet.Unicode)]
    static extern bool GetUserObjectInformation(IntPtr obj,int index,StringBuilder value,int length,out int needed);
    [DllImport("kernel32.dll",CharSet=CharSet.Unicode,SetLastError=true)]
    static extern bool CreateProcess(string file,StringBuilder command,IntPtr process,IntPtr thread,bool inherit,uint flags,IntPtr env,string cwd,ref Startup startup,out Child child);
    [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr handle);
    [DllImport("user32.dll")] static extern bool PostMessage(IntPtr h,uint msg,IntPtr w,IntPtr l);
    [DllImport("user32.dll",SetLastError=true)] static extern bool RegisterHotKey(IntPtr h,int id,uint modifiers,uint key);
    [DllImport("user32.dll")] static extern bool UnregisterHotKey(IntPtr h,int id);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h,out int pid);
    [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern int GetWindowText(IntPtr h,StringBuilder text,int size);
    [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern IntPtr FindWindow(string cls,string title);
    delegate bool Visit(IntPtr hwnd,IntPtr data);
    [DllImport("user32.dll")] static extern bool EnumDesktopWindows(IntPtr d,Visit f,IntPtr data);

    const string Origin="Default";
    internal readonly string Name="GlazeSession"+Guid.NewGuid().ToString("N");
    IntPtr desk;
    Process shell;
    readonly EventWaitHandle ready;
    public bool Running {get {return shell!=null && !shell.HasExited;}}
    static string NameOf(IntPtr h) {
        var result=new StringBuilder(256);
        int bytes;
        return h!=IntPtr.Zero && GetUserObjectInformation(h,2,result,512,out bytes)?result.ToString():"";
    }
    internal static string Current {get{return NameOf(GetThreadDesktop(GetCurrentThreadId()));}}
    internal static string Input {
        get {
            var h=OpenInputDesktop(0,false,1);
            try {return NameOf(h);} finally {if(h!=IntPtr.Zero) CloseDesktop(h);}
        }
    }
    internal static bool OnDefault {get{return String.Equals(Current,Origin,StringComparison.OrdinalIgnoreCase);}}
    internal static bool Return(string from) {
        if (!from.StartsWith("GlazeSession",StringComparison.Ordinal) || Input!=from) return false;
        var original=OpenDesktop(Origin,0,false,0x100);
        if(original==IntPtr.Zero)return false;
        try {return SwitchDesktop(original);} finally {CloseDesktop(original);}
    }

    internal Workspace() {
        ready=new EventWaitHandle(false,EventResetMode.ManualReset,@"Local\"+Name);
        desk=CreateDesktop(Name,IntPtr.Zero,IntPtr.Zero,0,0x1ff,IntPtr.Zero);
        if (desk==IntPtr.Zero) { ready.Dispose(); throw new Win32Exception(); }
    }
    internal Process Spawn(string executable,string args) {
        var path=Path.Combine(GlazeWindow.Home,executable);
        var start=new Startup{size=Marshal.SizeOf(typeof(Startup)),desktop=Name};
        Child child;
        if (!CreateProcess(path,new StringBuilder("\""+path+"\" "+args),IntPtr.Zero,IntPtr.Zero,false,0,
            IntPtr.Zero,GlazeWindow.Home,ref start,out child)) throw new Win32Exception();
        try {return Process.GetProcessById(child.pid);}
        finally {CloseHandle(child.thread);CloseHandle(child.process);}
    }
    internal void Prepare() {
        if (!Running) {
            // The parent remains on the original desktop throughout the session.
            if(shell!=null)shell.Dispose();
            ready.Reset();
            using(var host=Process.GetCurrentProcess())
                shell=Spawn("glaze-desktop.exe","--workspace "+Name+" "+host.Id);
            shell.Exited+=delegate {Return(Name);};
            shell.EnableRaisingEvents=true;
        }
        for(int n=0;n<150 && Running;n++)
            if(ready.WaitOne(100) && Running && Find(shell.Id)!=IntPtr.Zero)return; else if(ready.WaitOne(0))Thread.Sleep(30);
        throw new InvalidOperationException(Running?"The desktop did not become ready. Windows was left in place.":"The session ended before startup ("+shell.ExitCode+").");
    }
    internal void Enter() {
        if(!Running || !ready.WaitOne(0) || !OnDefault || !String.Equals(Input,Origin,StringComparison.OrdinalIgnoreCase))
            throw new InvalidOperationException("Return to your normal Windows desktop before starting the session.");
        if(!SwitchDesktop(desk)) throw new Win32Exception();
    }
    internal IntPtr Find(int pid) {
        IntPtr result=IntPtr.Zero;
        EnumDesktopWindows(desk,delegate(IntPtr h,IntPtr unused){
            int owner; GetWindowThreadProcessId(h,out owner);
            var title=new StringBuilder(256);
            if (owner==pid && IsWindowVisible(h) && GetWindowText(h,title,256)>0) {
                result=h;return false;
            }
            return true;
        },IntPtr.Zero);
        return result;
    }
    internal bool RequestClose(int pid) {
        var hwnd=Find(pid);
        return hwnd!=IntPtr.Zero && PostMessage(hwnd,0x10,IntPtr.Zero,IntPtr.Zero);
    }
    internal bool End() {
        if (!Running) return true;
        Return(Name);
        return RequestClose(shell.Id) && shell.WaitForExit(2300);
    }
    public void Dispose() {
        if (desk==IntPtr.Zero) return;
        Return(Name);
        if(shell!=null){if(Running)RequestClose(shell.Id);shell.Dispose();}
        CloseDesktop(desk);desk=IntPtr.Zero;
        ready.Dispose();
    }
    internal static int Run(string[] args) {
        int pid;
        if(args.Length!=3 || args[1]!=Current || !Current.StartsWith("GlazeSession",StringComparison.Ordinal) ||
            !int.TryParse(args[2],out pid) || FindWindow("Progman",null)!=IntPtr.Zero ||
            FindWindow("Shell_TrayWnd",null)!=IntPtr.Zero) return 2;
        var name=Current;
        try {
            using(var parent=Process.GetProcessById(pid))
            using(var readySignal=EventWaitHandle.OpenExisting(@"Local\"+name)) {
                var app=GlazeWindow.StartApplication();
                app.ShutdownMode=ShutdownMode.OnMainWindowClose;
                var window=new Desktop(false,name);
                app.MainWindow=window;
                long heartbeat=Stopwatch.GetTimestamp();
                var beat=new DispatcherTimer{Interval=TimeSpan.FromSeconds(2)};
                beat.Tick+=delegate {Interlocked.Exchange(ref heartbeat,Stopwatch.GetTimestamp());};
                beat.Start();
                // A frozen dispatcher must not trap input. The parent also handles process exits.
                var watchdog=new Thread(delegate() {
                    while(true) {
                        Thread.Sleep(2000);
                        if (parent.HasExited) {
                            Return(name);
                            app.Dispatcher.BeginInvoke(new Action(window.Close));
                            return;
                        }
                        if (Stopwatch.GetTimestamp()-Interlocked.Read(ref heartbeat)>Stopwatch.Frequency*10)
                            Return(name);
                    }
                }){IsBackground=true};
                window.SourceInitialized+=delegate {
                    var h=new WindowInteropHelper(window).Handle;
                    if(!RegisterHotKey(h,11,0x4003,0x23))throw new Win32Exception();
                    if(!RegisterHotKey(h,12,0x4003,0x24)) throw new Win32Exception();
                    HwndSource.FromHwnd(h).AddHook(delegate(IntPtr hwnd,int msg,IntPtr w,IntPtr l,ref bool handled) {
                        if(msg==0x312) {
                            if(w.ToInt32()==11) Return(name);
                            else {window.WindowState=WindowState.Maximized;window.Activate();window.FocusSearch();}
                            handled=true;
                        }
                        return IntPtr.Zero;
                    });
                    window.Closed+=delegate {UnregisterHotKey(h,11);UnregisterHotKey(h,12);};
                };
                window.ContentRendered+=delegate {readySignal.Set();};
                watchdog.Start();
                return app.Run(window);
            }
        } catch(Exception ex) {
            System.Diagnostics.Trace.TraceError(ex.ToString());
            return 1;
        }
        finally {Return(name);}
    }
}
}
