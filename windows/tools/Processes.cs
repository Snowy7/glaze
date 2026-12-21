using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Linq;
using System.Net.NetworkInformation;
using System.Runtime.InteropServices;
using System.Security.Principal;
using System.Text;
using System.Windows;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Media.Imaging;

namespace Glaze {
sealed class Sample {
    public int Id {get;set;}
    public string Name {get;set;}
    public string User {get;set;}
    public long Bytes {get;set;}
    public long PrivateBytes {get;set;}
    public double Cpu {get;set;}
    public double MemoryShare {get;set;}
    public double IO {get;set;}
    public double Reads {get;set;}
    public double Writes {get;set;}
    public long CpuTicks {get;set;}
    public long Born {get;set;}
    public int Threads {get;set;}
    public int Handles {get;set;}
    public string Load {get{return Snapshot.Percent(Cpu);}}
    public string Memory {get{return MiB.ToString("N1")+" MiB";}}
    public string Commit {get{return (PrivateBytes/1048576.0).ToString("N1")+" MiB";}}
    public string Rate {get{return Snapshot.Rate(IO);}}
    public string ReadRate {get{return Snapshot.Rate(Reads);}}
    public string WriteRate {get{return Snapshot.Rate(Writes);}}
    public string CpuTime {get{return Born==0?Snapshot.Unavailable:TimeSpan.FromTicks(CpuTicks).ToString(@"d\.hh\:mm\:ss");}}
    public string Started {get{return Born==0?Snapshot.Unavailable:new DateTime(Born,DateTimeKind.Utc).ToLocalTime().ToString("g");}}
    public string Kind {get{return Window!=null?"App":"Background";}}
    public string Glyph {get{return Glaze?"\uE9D9":Window!=null?"\uE737":"\uE713";}}
    public ImageSource Icon {get;set;}
    public long ReadBytes=-1,WriteBytes=-1;
    public string Path, Window;
    public double MiB {get{return Bytes/1048576.0;}}
    public bool Glaze;
    public bool Same(Sample s) {return s!=null && Id==s.Id && Born==s.Born;}
    public Sample() { Cpu=IO=Reads=Writes=-1; User=Snapshot.Unavailable; }
}

sealed class Snapshot {
    [StructLayout(LayoutKind.Sequential)]
    struct MemoryStatus {
        public uint Size,Load;
        public long Total,Free,PageFile,FreePageFile,Virtual,FreeVirtual,Extended;
    }
    [StructLayout(LayoutKind.Sequential)]
    struct IoCounters { public long Reads,Writes,Other,ReadBytes,WriteBytes,OtherBytes; }
    [DllImport("kernel32.dll")] static extern bool GlobalMemoryStatusEx(ref MemoryStatus memory);
    [DllImport("kernel32.dll")] static extern bool GetSystemTimes(out long idle,out long kernel,out long user);
    [DllImport("kernel32.dll")] static extern IntPtr OpenProcess(uint access,bool inherit,int pid);
    [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr handle);
    [DllImport("kernel32.dll")] static extern bool GetProcessTimes(IntPtr process,out long born,out long exit,out long kernel,out long user);
    [DllImport("kernel32.dll")] static extern bool GetProcessIoCounters(IntPtr process,out IoCounters counters);
    [DllImport("kernel32.dll",CharSet=CharSet.Unicode)]
    static extern bool QueryFullProcessImageName(IntPtr handle,uint flags,StringBuilder path,ref int length);
    [DllImport("advapi32.dll")] static extern bool OpenProcessToken(IntPtr process,uint access,out IntPtr token);
    delegate bool Visitor(IntPtr window,IntPtr data);
    [DllImport("user32.dll")] static extern bool EnumWindows(Visitor visitor,IntPtr data);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr window);
    [DllImport("user32.dll")] static extern IntPtr GetWindow(IntPtr window,int command);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr window,out int id);
    [DllImport("user32.dll",CharSet=CharSet.Unicode)]
    static extern int GetWindowText(IntPtr window,StringBuilder title,int capacity);
    [DllImport("shell32.dll",CharSet=CharSet.Unicode)]
    static extern uint ExtractIconEx(string file,int index,IntPtr large,out IntPtr small,uint count);
    [DllImport("user32.dll")] static extern bool DestroyIcon(IntPtr icon);

    internal const string Unavailable="\u2014";
    internal static string Percent(double value) {return value<0?Unavailable:value.ToString("0.0")+"%";}
    internal static string Rate(double n) {
        if(n<0)return Unavailable;
        if(n>=1048576)return (n/1048576).ToString("N1")+" MiB/s";
        if(n>=1024)return (n/1024).ToString("N1")+" KiB/s";
        return n.ToString("N0")+" B/s";
    }

    public long Idle, Total, Physical, Available;
    public double Cpu=-1, DiskRead=-1, DiskWrite=-1, Received=-1, Sent=-1;
    public double MemoryLoad {get{return Physical==0?-1:100.0*(Physical-Available)/Physical;}}
    public double Disk {get{return DiskRead<0 || DiskWrite<0?-1:DiskRead+DiskWrite;}}
    public double Network {get{return Received<0 || Sent<0?-1:Received+Sent;}}
    public readonly List<Sample> Rows=new List<Sample>();
    readonly Dictionary<string,IPInterfaceStatistics> interfaces=new Dictionary<string,IPInterfaceStatistics>();
    readonly long timestamp=Stopwatch.GetTimestamp();

    // Enumerate the current desktop once. Process.MainWindowHandle would scan every window per process.
    static Dictionary<int,string> Windows() {
        var apps=new Dictionary<int,string>();
        var title=new StringBuilder(512);
        EnumWindows(delegate(IntPtr window,IntPtr data) {
            int pid;
            if(IsWindowVisible(window) && GetWindow(window,4)==IntPtr.Zero &&
               GetWindowThreadProcessId(window,out pid)!=0 && !apps.ContainsKey(pid) &&
               GetWindowText(window,title,title.Capacity)>0)apps[pid]=title.ToString();
            return true;
        },IntPtr.Zero);
        return apps;
    }
    static string Owner(IntPtr process) {
        IntPtr token;
        if(!OpenProcessToken(process,8,out token))return Unavailable;
        try {
            using(var identity=new WindowsIdentity(token))return identity.Name;
        } catch(SystemException) {return Unavailable;}
        finally {CloseHandle(token);}
    }
    // Read small, local executable icons once per windowed process, off the UI thread.
    static ImageSource AppIcon(string path) {
        if(String.IsNullOrEmpty(path) || path.Length<3 || path[1]!=':')return null;
        IntPtr icon;
        if(ExtractIconEx(path,0,IntPtr.Zero,out icon,1)!=1 || icon==IntPtr.Zero)return null;
        try {
            var bitmap=Imaging.CreateBitmapSourceFromHIcon(icon,Int32Rect.Empty,BitmapSizeOptions.FromEmptyOptions());
            bitmap.Freeze();
            return bitmap;
        } catch(ArgumentException) {return null;}
        finally {DestroyIcon(icon);}
    }
    static void Inspect(Sample row,Sample previous,double seconds,long delta) {
        // PROCESS_QUERY_LIMITED_INFORMATION is enough even for many non-owned processes.
        var handle=OpenProcess(0x1000,false,row.Id);
        if(handle==IntPtr.Zero)return;
        try {
            long born,exit,kernel,user;
            if(!GetProcessTimes(handle,out born,out exit,out kernel,out user) || born<=0 || exit!=0)return;
            row.Born=DateTime.FromFileTimeUtc(born).Ticks;
            row.CpuTicks=kernel+user;
            IoCounters io;
            if(GetProcessIoCounters(handle,out io)) {row.ReadBytes=io.ReadBytes;row.WriteBytes=io.WriteBytes;}
            if(row.Same(previous)) {
                row.Path=previous.Path;row.User=previous.User;row.Glaze=previous.Glaze;
                if(delta>0)row.Cpu=Math.Min(100,Math.Max(0,100.0*(row.CpuTicks-previous.CpuTicks)/delta));
                if(seconds>0 && previous.ReadBytes>=0 && row.ReadBytes>=previous.ReadBytes && row.WriteBytes>=previous.WriteBytes) {
                    row.Reads=(row.ReadBytes-previous.ReadBytes)/seconds;
                    row.Writes=(row.WriteBytes-previous.WriteBytes)/seconds;
                    row.IO=row.Reads+row.Writes;
                }
            } else {
                row.User=Owner(handle);
                int length=1024;
                var file=new StringBuilder(length);
                if(QueryFullProcessImageName(handle,0,file,ref length))row.Path=file.ToString();
                // If the path can't be verified, keep Glaze-named processes protected.
                row.Glaze=row.Name.StartsWith("glaze-",StringComparison.OrdinalIgnoreCase) &&
                    (row.Path==null || row.Path.StartsWith(GlazeWindow.Home,StringComparison.OrdinalIgnoreCase));
            }
            if(row.Glaze || row.Window!=null)row.Icon=row.Same(previous) && (previous.Glaze || previous.Window!=null)?
                previous.Icon:AppIcon(row.Path);
        } finally {CloseHandle(handle);}
    }
    void ReadNetwork(Snapshot prior,double seconds) {
        try {
            foreach(var nic in NetworkInterface.GetAllNetworkInterfaces()) {
                if(nic.OperationalStatus!=OperationalStatus.Up || nic.NetworkInterfaceType==NetworkInterfaceType.Loopback)continue;
                IPInterfaceStatistics current,old;
                try { current=nic.GetIPStatistics(); } catch(NetworkInformationException) {continue;}
                interfaces[nic.Id]=current;
                if(prior==null || seconds<=0 || !prior.interfaces.TryGetValue(nic.Id,out old) ||
                   current.BytesReceived<old.BytesReceived || current.BytesSent<old.BytesSent)continue;
                Received=Math.Max(0,Received)+(current.BytesReceived-old.BytesReceived)/seconds;
                Sent=Math.Max(0,Sent)+(current.BytesSent-old.BytesSent)/seconds;
            }
        } catch(NetworkInformationException) { Received=Sent=-1; }
    }

    public static Snapshot Read(Snapshot prior,ICollection<int> hosts=null,bool all=true) {
        var state=new Snapshot();
        long kernel,user;
        if(!GetSystemTimes(out state.Idle,out kernel,out user))throw new InvalidOperationException("CPU counters unavailable.");
        state.Total=kernel+user;
        long delta=prior==null?0:state.Total-prior.Total;
        double seconds=prior==null?0:(state.timestamp-prior.timestamp)/(double)Stopwatch.Frequency;
        if(delta>0)state.Cpu=Math.Min(100,Math.Max(0,100.0*(delta-(state.Idle-prior.Idle))/delta));
        var mem=new MemoryStatus { Size=(uint)Marshal.SizeOf(typeof(MemoryStatus)) };
        if(GlobalMemoryStatusEx(ref mem)) {state.Physical=mem.Total;state.Available=mem.Free;}
        if(all)state.ReadNetwork(prior,seconds);
        var old=prior==null?new Dictionary<int,Sample>():prior.Rows.ToDictionary(s=>s.Id);
        var apps=Windows();
        foreach(var p in Process.GetProcesses())using(p) {
            if(p.Id==0)continue;
            try {
                if(!all && !p.ProcessName.StartsWith("glaze-",StringComparison.OrdinalIgnoreCase) &&
                   (hosts==null || !hosts.Contains(p.Id)))continue;
                var row=new Sample {Id=p.Id,Name=p.ProcessName,Bytes=p.WorkingSet64,PrivateBytes=p.PrivateMemorySize64,
                    Threads=p.Threads.Count,Handles=p.HandleCount};
                apps.TryGetValue(row.Id,out row.Window);
                Sample previous;
                old.TryGetValue(row.Id,out previous);
                Inspect(row,previous,seconds,delta);
                state.Rows.Add(row);
            } catch(System.ComponentModel.Win32Exception) {}
              catch(InvalidOperationException) {}
              catch(NotSupportedException) {}
        }
        return state;
    }
}

// Physical disk counters are distinct from per-process I/O, which can include pipes and network traffic.
sealed class DiskCounters : IDisposable {
    [StructLayout(LayoutKind.Sequential)]
    struct Value { public uint Status; public double Number; }
    [DllImport("pdh.dll")] static extern int PdhOpenQueryW(IntPtr source,IntPtr data,out IntPtr query);
    [DllImport("pdh.dll",CharSet=CharSet.Unicode)] static extern int PdhAddEnglishCounterW(IntPtr query,string path,IntPtr data,out IntPtr counter);
    [DllImport("pdh.dll")] static extern int PdhCollectQueryData(IntPtr query);
    [DllImport("pdh.dll")] static extern int PdhGetFormattedCounterValue(IntPtr counter,uint format,IntPtr type,out Value value);
    [DllImport("pdh.dll")] static extern int PdhCloseQuery(IntPtr query);
    IntPtr query,reads,writes;
    static double Rate(IntPtr counter) {
        Value v;
        return PdhGetFormattedCounterValue(counter,0x200|0x8000,IntPtr.Zero,out v)==0 && v.Status<=1?v.Number:-1;
    }
    internal void Update(Snapshot sample) {
        if(query==IntPtr.Zero) {
            if(PdhOpenQueryW(IntPtr.Zero,IntPtr.Zero,out query)!=0)return;
            if(PdhAddEnglishCounterW(query,@"\PhysicalDisk(_Total)\Disk Read Bytes/sec",IntPtr.Zero,out reads)!=0 ||
               PdhAddEnglishCounterW(query,@"\PhysicalDisk(_Total)\Disk Write Bytes/sec",IntPtr.Zero,out writes)!=0) {
                Dispose();return;
            }
        }
        if(PdhCollectQueryData(query)!=0)return;
        sample.DiskRead=Rate(reads);sample.DiskWrite=Rate(writes);
    }
    public void Dispose() {
        if(query!=IntPtr.Zero)PdhCloseQuery(query);
        query=IntPtr.Zero;
    }
}
}
