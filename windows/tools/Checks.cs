using System;
using System.Diagnostics;
using System.IO;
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
    static void Render(GlazeWindow win,string root,string name) {
        int width=(int)win.Width,height=(int)win.Height;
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
    static int Verify(string root) {
        if (!Directory.Exists(root) || Directory.GetFileSystemEntries(root).Length!=0) return 2;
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
        var performance=new Performance(true);
        var windows=new GlazeWindow[]{win,preview,capture,photos,tasks,performance,new Player(true)};
        foreach(var item in windows) {
            item.ShowInTaskbar=false; item.ShowActivated=false; item.Show();
            PumpUntil(()=>item.page.Children.Count>0,item.Title);
            Render(item,root,item.Title.Replace("Glaze ","").Replace(" ",""));
            logs.AppendLine("Rendered "+item.Title);
        }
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
        var running=new TaskManager(false); running.Show();
        PumpUntil(()=>running.page.Children.Count>3,"initializing processes");
        var list=(System.Windows.Controls.ListBox)running.page.Children[running.page.Children.Count-1];
        PumpUntil(()=>list.Items.Count>0,"live processes");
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
        Require(Performance.ServiceHosts().Count > 0, "read-only service host query");
        Require(!String.IsNullOrEmpty(Performance.Summary(next)), "measurement summary");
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
