using System;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Collections.Generic;
using System.Text;
using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Media;
using System.Windows.Media.Imaging;

namespace Glaze {
static class Checks {
    [STAThread] static int Main(string[] args) {
        if(args.Length==1 && args[0]=="--check-switch") {
            if(!Workspace.OnDefault)return 4;
            using(var session=new Workspace()) {
                string before=Workspace.Input;
                try {
                    session.Prepare();
                    session.Enter();
                    System.Threading.Thread.Sleep(2900);
                    if(Workspace.Input!=session.Name || !session.Running)return 5;
                } finally {
                    for(int n=0;n<6 && Workspace.Input==session.Name;n++) {
                        Workspace.Return(session.Name);
                        System.Threading.Thread.Sleep(150);
                    }
                }
                return Workspace.Input==before && session.End()?0:6;
            }
        }
        if(args.Length!=2 || args[0]!="--verify") return 2;
        try {return Verify(args[1]);}
        catch(Exception e) {File.WriteAllText(Path.Combine(args[1],"error.txt"),e.ToString());return 1;}
    }
    static void Require(bool ok,string message) {
        if (!ok) throw new InvalidOperationException(message);
    }
    static void Render(Window win,string root,string name) {
        int width=(int)win.Width,height=(int)(Double.IsNaN(win.Height)?win.ActualHeight:win.Height);
        win.Measure(new Size(width,height));
        win.Arrange(new Rect(0,0,width,height));win.UpdateLayout();
        var image=new RenderTargetBitmap(width,height,96,96,PixelFormats.Pbgra32);
        image.Render(win);
        using(var f=File.Create(Path.Combine(root,name+".png"))) ImageWindow.WritePng(image,f);
    }
    [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern IntPtr FindWindow(string cls,string title);
    static void PumpUntil(Func<bool> ready, string context) {
        var frame=new System.Windows.Threading.DispatcherFrame();
        var started=Stopwatch.StartNew();
        var timer=new System.Windows.Threading.DispatcherTimer {Interval=TimeSpan.FromMilliseconds(30)};
        timer.Tick += delegate { if (ready() || started.Elapsed.TotalSeconds>12) frame.Continue=false; };
        timer.Start();
        try { System.Windows.Threading.Dispatcher.PushFrame(frame); }
        finally { timer.Stop(); }
        Require(ready(),context);
    }
    // Deterministic render data lives exclusively in the checks executable.
    static Snapshot TaskSample(int frame) {
        var data=new Snapshot {Cpu=26+Math.Sin(frame*.8)*9+(frame%7==0?18:0),Physical=16L<<30,
            Available=(long)((7+Math.Cos(frame*.35)*.7)*(1L<<30)),DiskRead=540000+Math.Cos(frame)*290000,
            DiskWrite=2012000+(frame%4==1?4800000:0),Received=413500+Math.Cos(frame*.62)*389300,Sent=32016};
        int n=0;
        foreach(var name in new[]{"Studio","Terminal","glaze-wallpaper","Photos","Mail","glaze-shell","Notes",
            "glaze-index","Calendar","glaze-core","Music","glaze-guard","Calculator","glaze-plugins","Clock","Settings"}) {
            bool glaze=name.StartsWith("glaze-");
            data.Rows.Add(new Sample {Name=name,Glaze=glaze,Window=glaze?null:name,User=glaze?@"PC\Local":@"PC\Alex",
                Id=1024+n*291,Born=new DateTime(2026,1,2,3,4,5,DateTimeKind.Utc).Ticks,
                Threads=8+n,Handles=723+n,Path=@"C:\Apps\"+name+".exe",
                Bytes=(long)((986.2+Math.Cos(frame*.4)*68)/(n+1)*1048576),PrivateBytes=(long)(788.8/(n+1)*1048576),
                Cpu=(9+Math.Sin(frame*.7)*4)/(n+1),IO=n%3==0?0:950111.0/(n+1),
                CpuTicks=(long)TimeSpan.FromSeconds(75+n*104).Ticks,Reads=n%3==0?0:508430.0/(n+1),Writes=n%3==0?0:441681.0/(n+1)});
            n++;
        }
        return data;
    }
    static string ThemeFile(string root) {
        return Path.Combine(root,"profile","Roaming","glaze","config.json");
    }
    const string warm=@"{""look"":{""appearance"":""dark"",""style"":""liquid"",""accent"":""#B85E2E"",""material"":{""tint"":""#211F21""},""shape"":{""corners"":9}}}";
    const string light=@"{""look"":{""appearance"":""light"",""style"":""fluent"",""accent"":""#22665C"",""material"":{""tint"":""#F4F5F2""},""shape"":{""corners"":3}}}";
    static void CheckTasks(TaskManager tasks,string root) {
        var grid=tasks.processes;
        Require(grid.Items.Count==16 && grid.At(0).Id==1024,"numeric working set sort");
        grid.SelectedIndex=1;
        var selected=grid.Selected;
        var update=TaskSample(30);
        update.Rows[1].Bytes=2000L<<20;
        tasks.Publish(update);
        PumpUntil(()=>grid.At(0).Id==selected.Id,"live sort after refresh");
        Require(grid.Selected.Same(selected) && grid.Selected.Bytes==2000L<<20,"selection followed the same process");
        Render(tasks,root,"ProcessDetails");
        if(!GlazeWindow.Contrast) {
            Require(GlazeWindow.Base.Color.ToString()=="#FF211F21" && GlazeWindow.Accent.Color.ToString()=="#FFB85E2E","Files theme on startup "+GlazeWindow.Base.Color+" "+GlazeWindow.Accent.Color);
            var config=ThemeFile(root);
            File.WriteAllText(config+".tmp",light);
            File.Replace(config+".tmp",config,null);
            PumpUntil(()=>GlazeWindow.Base.Color.ToString()=="#FFF4F5F2","live light theme");
            Require(grid==tasks.processes && grid.Selected.Same(selected) && GlazeWindow.Accent.Color.ToString()=="#FF22665C","selection and live accent");
            Render(tasks,root,"LightTasks");
            File.WriteAllText(config,warm);
            PumpUntil(()=>GlazeWindow.Base.Color.ToString()=="#FF211F21","live dark theme");
        }
        var reused=TaskSample(31);
        reused.Rows[1].Born++;
        tasks.Publish(reused);
        Require(grid.Selected==null,"selection survived PID reuse");
        tasks.search.Text="1024";
        Require(grid.Items.Count==1 && grid.At(0).Id==1024,"PID filter");
        tasks.search.Clear();
        var dialog=tasks.TaskDialog();
        dialog.ShowActivated=false;
        dialog.Show();
        Render(dialog,root,"RunTask");
        dialog.Close();
        tasks.services=new List<TaskManager.Service>{
            new TaskManager.Service {Name="Spooler",Display="Print Spooler",State="Running",Mode="Auto",Id=1024,AsOf=DateTime.UtcNow.Ticks,User="LocalSystem"},
            new TaskManager.Service {Name="WSearch",Display="Windows Search",State="Stopped",Mode="Manual",User="LocalSystem"}};
        tasks.startups=new List<TaskManager.Startup>{
            new TaskManager.Startup {Name="Terminal",Scope="Current user",Source="Startup folder",Location=@"C:\Programs\Startup"}};
        foreach(var tab in new[]{TaskManager.Section.Performance,TaskManager.Section.Details,TaskManager.Section.Users,TaskManager.Section.Services,
            TaskManager.Section.Startup,TaskManager.Section.Glaze}) {
            tasks.Navigate(tab);
            tasks.Dispatcher.Invoke(System.Windows.Threading.DispatcherPriority.ApplicationIdle,new Action(delegate {}));
            Render(tasks,root,tab.ToString());
        }
        tasks.Rebuild();
        tasks.Navigate(TaskManager.Section.Processes);
        tasks.Width=720;tasks.Height=480;
        tasks.processes.SelectedIndex=0;
        tasks.Dispatcher.Invoke(System.Windows.Threading.DispatcherPriority.ApplicationIdle,new Action(delegate {}));
        Render(tasks,root,"TasksCompact");
    }
    static int Verify(string root) {
        if (!Directory.Exists(root) || Directory.GetFileSystemEntries(root).Length!=0) return 2;
        Directory.CreateDirectory(Path.GetDirectoryName(ThemeFile(root)));
        var local=Directory.CreateDirectory(Path.Combine(root,"profile","Local"));
        Directory.CreateDirectory(Path.Combine(local.FullName,"glaze"));
        Environment.SetEnvironmentVariable("APPDATA",Path.Combine(root,"profile","Roaming"));
        Environment.SetEnvironmentVariable("LOCALAPPDATA",local.FullName);
        File.WriteAllText(ThemeFile(root),warm);
        var app=GlazeWindow.StartApplication();
        app.ShutdownMode=ShutdownMode.OnExplicitShutdown;
        app.DispatcherUnhandledException += (sender,e) => {
            File.WriteAllText(Path.Combine(root,"error.txt"),e.Exception.ToString());
            Environment.Exit(1);
        };
        Require(FindWindow("Progman",null)==IntPtr.Zero && FindWindow("Shell_TrayWnd",null)==IntPtr.Zero,"Use isolated test desktop");
        var logs=new StringBuilder();
        logs.AppendLine("Explorer taskbar present = False");
        var win=new Settings(true) {testProfile=Path.Combine(root,"settings")};
        var preview=new Desktop(true);
        var capture=new CaptureWindow(true);
        var photos=new Photos(true);
        var tasks=new TaskManager(true);
        for(int frame=0;frame<30;frame++)tasks.Publish(TaskSample(frame));
        var windows=new GlazeWindow[]{win,preview,capture,photos,tasks,new Player(true)};
        foreach(var item in windows) {
            item.ShowInTaskbar=false; item.ShowActivated=false; item.Show();
            PumpUntil(()=>item.page.Children.Count>0,item.Title);
            Render(item,root,item.Title.Replace("Glaze ","").Replace(" ",""));
            logs.AppendLine("Rendered "+item.Title);
        }
        CheckTasks(tasks,root);
        logs.AppendLine("PASS integrated task pages, live sorting, selection, PID reuse, search and compact layout");
        Require(win.message.Text!="No matching settings","initial settings state");
        win.search.Text="missing-setting-test";
        Require(win.message.Text=="No matching settings","unmatched filter");
        win.search.Text="battery";
        Require(win.message.Text!="No matching settings","valid settings filter");
        win.search.Text="";
        preview.search.Text="Photos";
        Require(preview.message.Text.StartsWith("1 result "), "filter results");
        var pixels=Photos.ReadImage(Path.Combine(root,"DesktopPreview.png"));
        var crop=CaptureWindow.Crop(pixels,new Rect(0,0,300,200),pixels.PixelWidth/2.0,pixels.PixelHeight/2.0);
        Require(crop.PixelWidth==600 && crop.PixelHeight==400,"scaled crop");
        photos.photo=crop; photos.Rebuild(); Render(photos,root,"PhotoOpen");
        Require(Photos.PixelArea(new Rect(50,50,100,100),200,200,600,300)==new Int32Rect(150,0,300,300),"letterboxed crop");
        Require(Photos.PixelArea(new Rect(0,0,20,20),200,200,600,300).IsEmpty,"ignore empty margins");
        photos.CropMode(); photos.Rebuild();
        capture.photo=crop; capture.Height=530; capture.Rebuild(); Render(capture,root,"AfterCapture");
        using(var child=CaptureWindow.PipeToPhotos(crop)) {
            try {
                PumpUntil(()=>{
                    child.Refresh();
                    return child.HasExited || child.MainWindowTitle=="Screenshot  \u2014  Glaze Photos";
                },"capture did not reach Photos");
                Require(!child.HasExited,"Photos exited before opening capture");
                logs.AppendLine("PASS Capture to standalone Photos over standard input");
            } finally {
                if(!child.HasExited) { child.CloseMainWindow(); Require(child.WaitForExit(4000),"viewer shutdown"); }
            }
        }
        var rotated=new TransformedBitmap(crop,new RotateTransform(90));
        Require(rotated.PixelWidth==400 && rotated.PixelHeight==600,"quarter turn");
        ImageWindow.SavePng(rotated,Path.Combine(root,"selection.png"));
        ImageWindow.SavePng(crop,Path.Combine(root,"selection.png"));
        Require(Photos.ReadImage(Path.Combine(root,"selection.png")).PixelWidth==600,"PNG roundtrip");
        var patch=EditableWindow.Patch("Efficiency",new[]{EditableWindow.Set("/engine/fps",24),EditableWindow.Set("/system/power_mode","efficiency"),
            EditableWindow.Set("/pause_on_battery",true),EditableWindow.Set("/pause_on_fullscreen",true),EditableWindow.Set("/engine/during_games","pause")});
        var plan=win.Control("patch --stdin",patch);
        Require(!File.Exists(Path.Combine(win.testProfile,"config.json")),"preview wrote data");
        var applied=win.Control("patch --stdin --apply --expected-state "+plan["expected_state"],patch);
        Require(Object.Equals(EditableWindow.Get(win.Control("inspect config --effective"),"documents/config/effective/engine/fps"),24),"fps update");
        var undo="undo --id "+applied["history_id"];
        win.Control(undo+" --apply --expected-state "+win.Control(undo)["expected_state"]);
        Require(!File.Exists(Path.Combine(win.testProfile,"config.json")),"undo");
        foreach(var item in windows) item.Close();
        var opened=new Photos(false,Path.Combine(root,"selection.png"));
        opened.Show();
        PumpUntil(()=>opened.photo!=null,"image launch");
        Require(opened.photo.PixelWidth==600 && opened.photo.PixelHeight==400,"image dimensions");
        var live=new Settings(false){testProfile=Path.Combine(root,"live-profile")};
        live.Show();
        PumpUntil(()=>live.page.Children.Count>2,"initializing settings");
        var form=(System.Windows.Controls.StackPanel)((System.Windows.Controls.ScrollViewer)
            live.page.Children[live.page.Children.Count-1]).Content;
        PumpUntil(()=>form.Children.Count>5,"asynchronous settings");
        var running=new TaskManager(false,true); running.Show();
        PumpUntil(()=>running.latest!=null && running.latest.Cpu>=0,"live Performance");
        Require(running.processes==null && running.latest.Physical>0,"direct Performance launch");
        running.Navigate(TaskManager.Section.Processes);
        Require(running.processes.Items.Count>0,"live processes");
        Sample self;
        using(var current=Process.GetCurrentProcess())self=running.latest.Rows.Single(s=>s.Id==current.Id);
        Require(self.IO>=0 && self.User!=Snapshot.Unavailable && self.Path!=null && self.Glaze,"process ownership, I/O and Glaze guard");
        logs.AppendLine("PASS live physical memory, process identity and I/O. Disk "+Snapshot.Rate(running.latest.Disk)+", network "+Snapshot.Rate(running.latest.Network));
        running.PauseUpdates();
        Require(!running.pulse.IsEnabled,"pause updates");
        running.PauseUpdates();
        running.Navigate(TaskManager.Section.Services);
        PumpUntil(()=>running.services!=null && running.services.Count>0,"live services");
        running.Navigate(TaskManager.Section.Startup);
        PumpUntil(()=>running.startups!=null,"live startup registrations");
        running.Close();
        Require(opened.IsVisible && live.IsVisible,"independent window lifetime");
        live.Close();opened.Close();
        logs.AppendLine("PASS independent windows, live process table, async preferences and opening a photo");
        var wav=Path.Combine(root,"silent.wav");
        using(var bw=new BinaryWriter(File.Create(wav))) {
            bw.Write(Encoding.ASCII.GetBytes("RIFF")); bw.Write(16036);
            bw.Write(Encoding.ASCII.GetBytes("WAVEfmt ")); bw.Write(16);bw.Write((short)1);bw.Write((short)1);
            bw.Write(8000);bw.Write(16000);bw.Write((short)2);bw.Write((short)16);
            bw.Write(Encoding.ASCII.GetBytes("data"));bw.Write(16000);bw.Write(new byte[16000]);
        }
        var player=new Player(false,wav);player.Show();
        PumpUntil(()=>player.Opened || player.message.Text.StartsWith("Cannot play"),"media load");
        Require(player.Opened,"silent WAV decoder");
        player.Close();logs.AppendLine("PASS local media decoder with one second of silence");
        var tempFolder=Directory.CreateDirectory(Path.Combine(root,"build-cache")).FullName;
        string note=Path.Combine(tempFolder,"note.txt"),other=Path.Combine(tempFolder,"excluded.txt");
        string journal=Path.Combine(root,"indexing.json");
        File.WriteAllText(note,"disposable");File.WriteAllText(other,"existing");
        File.SetAttributes(other,FileAttributes.NotContentIndexed);
        var indexPlan=Indexing.Review(tempFolder);
        Require(!indexPlan.Ids.ContainsKey("excluded.txt"),"respect pre-existing exclusions");
        if(indexPlan.Ids.ContainsKey("note.txt")){
            Indexing.Apply(journal,indexPlan);
            Require(File.GetAttributes(note).HasFlag(FileAttributes.NotContentIndexed),"index preference applied");
            Indexing.Restore(journal,Indexing.Read(journal));
            Require(!File.GetAttributes(note).HasFlag(FileAttributes.NotContentIndexed) && File.GetAttributes(other).HasFlag(FileAttributes.NotContentIndexed),"index undo");
            logs.AppendLine("PASS Windows content index exclusion and exact undo");
        }
        var first=Snapshot.Read(null);
        System.Threading.Thread.Sleep(280);
        var next=Snapshot.Read(first);
        Require(next.Cpu>=0 && next.Cpu<=100 && next.Rows.Count>0,"live CPU sampling");
        Require(TaskManager.ServiceHosts().Count > 0, "read-only service host query");
        var synthetic=TaskSample(1);
        var roster=new Dictionary<int,string>{{1024,"first, second"}};
        Require(TaskManager.Reading.From(synthetic,roster,synthetic.Rows[0].Born).Count==1 &&
            TaskManager.Reading.From(synthetic,roster,synthetic.Rows[0].Born-1).Count==0,"shared service host and PID reuse");
        logs.AppendLine("PASS service host grouping and performance report");
        logs.AppendLine("PASS isolated preview, apply, undo, live CPU, DPI crop, saved PNG");
        using(var session=new Workspace()) {
            string before=Workspace.Input;
            session.Prepare();
            using(var child=session.Spawn("glaze-photos.exe","")) {
                try {PumpUntil(()=>session.Find(child.Id)!=IntPtr.Zero,"alternate desktop app launch");}
                finally {session.RequestClose(child.Id); Require(child.WaitForExit(5000),"close workspace app");}
            }
            Require(session.End(),"workspace shell exit");
            Require(before==Workspace.Input,"input desktop was changed");
            logs.AppendLine("PASS separate Explorer-free session, app launch, return and cleanup without switching input");
        }
        File.WriteAllText(Path.Combine(root,"summary.txt"),logs.ToString());
        return 0;
    }
}
}
