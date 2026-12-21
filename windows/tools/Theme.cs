// Files resolves the Glaze theme once per change. The tools keep their own controls,
// selection, scroll position and telemetry alive while replacing presentation values.
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Text;
using System.Threading.Tasks;
using System.Web.Script.Serialization;
using System.Windows;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Threading;

namespace Glaze {
abstract partial class GlazeWindow {
    internal static readonly SolidColorBrush Base = SystemColors.WindowBrush.Clone(),
        Rail = SystemColors.WindowBrush.Clone(), Card = SystemColors.ControlBrush.Clone(),
        Line = SystemColors.ControlLightBrush.Clone(), Separator = SystemColors.ControlDarkBrush.Clone(),
        Ink = SystemColors.WindowTextBrush.Clone(), Soft = SystemColors.WindowTextBrush.Clone(),
        Accent = SystemColors.HighlightBrush.Clone(), AccentInk = SystemColors.HighlightTextBrush.Clone(),
        Chosen = SystemColors.HighlightBrush.Clone(),
        OnAccent = SystemColors.HighlightTextBrush.Clone(), Danger = SystemColors.WindowTextBrush.Clone(),
        Success = SystemColors.WindowTextBrush.Clone(), Warning = SystemColors.WindowTextBrush.Clone(),
        MemoryInk = SystemColors.WindowTextBrush.Clone(), Hover = SystemColors.ControlBrush.Clone(),
        Thumb = SystemColors.ControlDarkBrush.Clone();

    static readonly Dictionary<string,SolidColorBrush> roles = new Dictionary<string,SolidColorBrush> {
        {"Base",Base},{"Rail",Rail},{"Card",Card},{"Line",Line},{"Separator",Separator},
        {"Ink",Ink},{"Soft",Soft},{"Accent",Accent},{"AccentInk",AccentInk},{"Chosen",Chosen},{"Danger",Danger},
        {"OnAccent",OnAccent},{"Success",Success},{"Warning",Warning},{"Memory",MemoryInk},
        {"Hover",Hover},{"Thumb",Thumb}
    };

    internal sealed class Palette {
        public bool dark {get;set;}
        public string font {get;set;}
        public double radius {get;set;}
        public double control {get;set;}
        public Dictionary<string,string> colors {get;set;}
    }

    static string ReadTheme() {
        try {
            var info = new ProcessStartInfo(Path.Combine(Home,"glaze-files.exe"),"--print-theme") {
                UseShellExecute=false, CreateNoWindow=true, RedirectStandardOutput=true,
                StandardOutputEncoding=Encoding.UTF8
            };
            using(var child=Process.Start(info)) {
                var output=child.StandardOutput.ReadToEndAsync();
                if(!child.WaitForExit(2500)) {
                    child.Kill();
                    return null;
                }
                if(child.ExitCode!=0)return null;
                return output.Result;
            }
        } catch(Exception e) {
#if TOOL_TESTS
            throw new InvalidOperationException("Read theme", e);
#else
            Trace.TraceWarning("Glaze theme unavailable: "+e.Message);
            return null;
#endif
        }
    }

    static bool dark;
    static double corners;
    static string applied;
    static void ApplyTheme(string json) {
        if(String.IsNullOrEmpty(json) || json==applied || Contrast)return;
        try {
            var theme=new JavaScriptSerializer().Deserialize<Palette>(json);
            // Validate every role before changing any live brush.
            var colors=roles.Keys.ToDictionary(k=>k,k=>(Color)ColorConverter.ConvertFromString(theme.colors[k]));
            var font=new FontFamily(String.IsNullOrWhiteSpace(theme.font)?"Segoe UI":theme.font);
            var resources=Application.Current.Resources;
            dark=theme.dark;
            corners=Math.Max(0,theme.radius);
            resources["Glaze.Font"]=font;
            resources["Glaze.CardRadius"]=new CornerRadius(Math.Min(12,corners));
            resources["Glaze.ControlRadius"]=new CornerRadius(Math.Max(0,theme.control));
            // Application resources freeze Freezables. Templates get snapshots
            // via DynamicResource, code-created controls keep the mutable source.
            foreach(var role in roles) {
                role.Value.Color=colors[role.Key];
                resources["Glaze."+role.Key]=role.Value.Clone();
            }
            foreach(Window window in Application.Current.Windows)StyleFrame(window);
            applied=json;
        } catch(Exception e) {
#if TOOL_TESTS
            throw new InvalidOperationException("Apply theme", e);
#else
            Trace.TraceWarning("Glaze palette unavailable: "+e.Message);
#endif
        }
    }

    protected static void StyleFrame(Window window) {
        var hwnd=new WindowInteropHelper(window).Handle;
        if(Contrast || hwnd==IntPtr.Zero)return;
        int mode=dark?1:0, corner=corners==0?1:corners<=4?3:2;
        DwmSetWindowAttribute(hwnd,20,ref mode,sizeof(int));
        DwmSetWindowAttribute(hwnd,33,ref corner,sizeof(int));
        int caption=Base.Color.R|(Base.Color.G<<8)|(Base.Color.B<<16);
        int label=Ink.Color.R|(Ink.Color.G<<8)|(Ink.Color.B<<16);
        DwmSetWindowAttribute(hwnd,35,ref caption,sizeof(int));
        DwmSetWindowAttribute(hwnd,36,ref label,sizeof(int));
    }

    static void StartTheme(Application app) {
        foreach(var role in roles)app.Resources["Glaze."+role.Key]=role.Value.Clone();
        app.Resources["Glaze.Font"]=SystemFonts.MessageFontFamily;
        app.Resources["Glaze.CardRadius"]=new CornerRadius(8);
        app.Resources["Glaze.ControlRadius"]=new CornerRadius(6);
        if(Contrast)return;
        ApplyTheme(ReadTheme());

        // Editors replace files atomically. Coalesce save bursts and let at
        // most one background read run, even while a slider is being dragged.
        var timer=new DispatcherTimer { Interval=TimeSpan.FromMilliseconds(180) };
        bool busy=false, closed=false;
        Action refresh=delegate {
            timer.Stop();
            if(!closed)timer.Start();
        };
        timer.Tick+=async delegate {
            if(busy)return;
            timer.Stop();
            busy=true;
            try {
                var next=await Task.Run(()=>ReadTheme());
                if(!closed && !timer.IsEnabled)ApplyTheme(next);
            } finally { busy=false; }
        };
        var watches=new List<FileSystemWatcher>();
        var files=new HashSet<string>(new[]{"config.json","bars.json","palette.json"},StringComparer.OrdinalIgnoreCase);
        FileSystemEventHandler changed=delegate(object sender, FileSystemEventArgs e) {
            if(files.Contains(e.Name))
                app.Dispatcher.BeginInvoke(refresh);
        };
        foreach(var variable in new[]{"APPDATA","LOCALAPPDATA"}) {
            var root=Environment.GetEnvironmentVariable(variable);
            if(String.IsNullOrEmpty(root))continue;
            var dir=Path.Combine(root,"glaze");
            if(!Directory.Exists(dir))continue;
            try {
                var watcher=new FileSystemWatcher(dir,"*.json");
                watches.Add(watcher);
                watcher.Changed+=changed;
                watcher.Created+=changed;
                watcher.Deleted+=changed;
                watcher.Renamed+=(s,e)=>changed(s,e);
                watcher.EnableRaisingEvents=true;
            } catch(IOException e) {Trace.TraceWarning(e.Message);}
              catch(UnauthorizedAccessException e) {Trace.TraceWarning(e.Message);}
        }
        Microsoft.Win32.UserPreferenceChangedEventHandler preference=(s,e)=>app.Dispatcher.BeginInvoke(refresh);
        Microsoft.Win32.SystemEvents.UserPreferenceChanged+=preference;
        app.Exit+=delegate {
            closed=true;
            timer.Stop();
            Microsoft.Win32.SystemEvents.UserPreferenceChanged-=preference;
            foreach(var watch in watches)watch.Dispose();
        };
    }
}
}
