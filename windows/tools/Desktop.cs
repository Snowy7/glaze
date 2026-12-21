using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Media.Imaging;

namespace Glaze {
sealed class Desktop : GlazeWindow {
    [STAThread] static int Main(string[] args) {
        if(args.Length>0 && args[0]=="--workspace")return Workspace.Run(args);
        return Launch(()=>new Desktop(false));
    }
    readonly string session;
    Workspace workspace;
    bool starting;
    Action updateWindows;
    internal Desktop(bool testing,string active=null) : base(active==null?"Glaze Desktop Preview":"Glaze Desktop",1160,766,testing,30) {
        session=active;
        if(!Contrast) Background=new LinearGradientBrush(Color.FromRgb(24,35,53),Color.FromRgb(11,12,17),72);
        if(session!=null) {
            WindowStyle=WindowStyle.None;WindowState=WindowState.Maximized;
            Loaded+=delegate { ArrangeScreens(); };
            Microsoft.Win32.SystemEvents.DisplaySettingsChanged+=DisplayChanged;
            Closed+=delegate { Microsoft.Win32.SystemEvents.DisplaySettingsChanged-=DisplayChanged; };
        }
        Activated+=delegate {if(updateWindows!=null)updateWindows();};
        Closing+=(s,e)=>{
            if(starting){e.Cancel=true;return;}
            if(session!=null && Windows().Count>0) {
                e.Cancel=true;
                Workspace.Return(session);
                return;
            }
            if(workspace!=null) {
                if(!workspace.End()) {
                    e.Cancel=true;
                    message.Text="Close the apps on the other desktop before ending the session.";
                    return;
                }
                workspace.Dispose(); workspace=null;
            }
        };
    }
    readonly List<Window> sideScreens=new List<Window>();
    [DllImport("user32.dll")] static extern bool SetWindowPos(IntPtr h,IntPtr order,int x,int y,int width,int height,uint flags);
    void DisplayChanged(object sender,EventArgs e) {
        Dispatcher.BeginInvoke(new Action(()=>{if(IsVisible) ArrangeScreens();}));
    }
    void ArrangeScreens() {
        foreach(var old in sideScreens)old.Close();
        sideScreens.Clear();
        foreach(var screen in System.Windows.Forms.Screen.AllScreens) {
            if(screen.Primary)continue;
            var commands=Row();
            commands.Children.Add(Primary("Show desktop",()=>{Activate();FocusSearch();},"\uE7F4"));
            commands.Children.Add(Button("Return to Windows",()=>Workspace.Return(session),"\uE72B"));
            commands.HorizontalAlignment=HorizontalAlignment.Center;
            commands.VerticalAlignment=VerticalAlignment.Bottom;
            commands.Margin=new Thickness(0,0,0,32);
            var surface=new Window {Title="Glaze Desktop",Background=Background,
                WindowStyle=WindowStyle.None,ShowInTaskbar=false,ShowActivated=false,
                ResizeMode=ResizeMode.NoResize,Content=commands};
            var bounds=screen.Bounds;
            surface.Show();
            SetWindowPos(new WindowInteropHelper(surface).Handle,new IntPtr(1),
                bounds.X,bounds.Y,bounds.Width,bounds.Height,0x10);
            sideScreens.Add(surface);
        }
    }
    internal void FocusSearch() {
        if(search!=null){search.Focus();search.SelectAll();}
    }
    async void StartSession(Button trigger) {
        if(fixture || starting || !Workspace.OnDefault)return;
        if(workspace==null && MessageBox.Show(this,
            "Open a separate Windows desktop without the Explorer shell? Your original windows will stay open.\n\nCtrl+Alt+Home shows Glaze. Ctrl+Alt+End returns here. Some apps may open on their existing desktop.",
            "Glaze Desktop",MessageBoxButton.OKCancel,MessageBoxImage.Information,MessageBoxResult.Cancel)!=MessageBoxResult.OK)return;
        starting=true;trigger.IsEnabled=false;
        try {
            if(workspace==null)workspace=new Workspace();
            await Task.Run(()=>workspace.Prepare());
            if(!IsActive) {message.Text="The session is ready. Click Resume when you are ready to switch.";return;}
            workspace.Enter();
        } catch(Exception ex){message.Text=ex.Message;}
        finally {starting=false;trigger.IsEnabled=true;trigger.Content=workspace!=null && workspace.Running?"Resume session":"Start session";}
    }
    sealed class Target {public int Id; public IntPtr Handle;}
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hwnd,out int pid);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll")] static extern IntPtr GetWindow(IntPtr hwnd,int cmd);
    [DllImport("user32.dll")] static extern int GetWindowLong(IntPtr hwnd,int index);
    [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern int GetWindowText(IntPtr hwnd,System.Text.StringBuilder text,int capacity);
    delegate bool Callback(IntPtr hwnd,IntPtr data);
    [DllImport("user32.dll")] static extern bool EnumWindows(Callback visit,IntPtr data);
    [DllImport("user32.dll")] static extern bool SetForegroundWindow(IntPtr window);
    [DllImport("user32.dll")] static extern bool ShowWindowAsync(IntPtr window,int command);
    [DllImport("user32.dll")] static extern bool IsIconic(IntPtr window);
    void ActivateWindow(Target d) {
        var h=d.Handle;
        int id;
        if(GetWindowThreadProcessId(h,out id)==0 || id!=d.Id || !IsWindowVisible(h)) {
            message.Text="Window has closed. Press F5 to refresh.";return;
        }
        if(IsIconic(h))ShowWindowAsync(h,9);
        if(!SetForegroundWindow(h))message.Text="Windows declined the switch.";
    }
    // The experiment uses its own surface, shortcut inventory and foreground switching.
    // It never registers itself as the OS shell or depends on Progman/WorkerW.
    sealed class Destination {
        public string Name, File;
        public Target Window;
    }
    [StructLayout(LayoutKind.Sequential, CharSet=CharSet.Unicode)]
    struct FileIcon {
        public IntPtr Handle;
        public int Index;
        public uint Attributes;
        [MarshalAs(UnmanagedType.ByValTStr,SizeConst=260)] public string Name;
        [MarshalAs(UnmanagedType.ByValTStr,SizeConst=80)] public string Type;
    }
    [DllImport("shell32.dll",CharSet=CharSet.Unicode)]
    static extern IntPtr SHGetFileInfo(string path, uint attrs, out FileIcon icon, uint size, uint flags);
    [DllImport("user32.dll")] static extern bool DestroyIcon(IntPtr icon);
    static ImageSource ShortcutArt(string file) {
        FileIcon icon;
        if (SHGetFileInfo(file,0,out icon,(uint)Marshal.SizeOf(typeof(FileIcon)),0x100) == IntPtr.Zero ||
            icon.Handle == IntPtr.Zero) return null;
        try {
            var image = Imaging.CreateBitmapSourceFromHIcon(icon.Handle,Int32Rect.Empty,BitmapSizeOptions.FromEmptyOptions());
            image.Freeze(); return image;
        } finally { DestroyIcon(icon.Handle); }
    }

    static List<Destination> Programs() {
        var found = new List<Destination>();
        var seen = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        foreach (var folder in new[]{Environment.SpecialFolder.Programs,Environment.SpecialFolder.CommonPrograms}) {
            var root = Environment.GetFolderPath(folder);
            if (String.IsNullOrEmpty(root)) continue;
            var todo = new Stack<string>();
            todo.Push(root);
            while (todo.Count != 0) {
                var dir = todo.Pop();
                try {
                    foreach (var sub in Directory.GetDirectories(dir))
                        if ((File.GetAttributes(sub) & FileAttributes.ReparsePoint) == 0) todo.Push(sub);
                    foreach (var file in Directory.GetFiles(dir,"*.lnk")) {
                        var name = Path.GetFileNameWithoutExtension(file);
                        if (name.StartsWith("Uninstall",StringComparison.OrdinalIgnoreCase) ||
                            !seen.Add(file.Substring(root.Length))) continue;
                        found.Add(new Destination {Name=name, File=file});
                    }
                } catch (UnauthorizedAccessException) { }
                  catch (IOException) { }
            }
        }
        return found.OrderBy(d => d.Name,StringComparer.CurrentCultureIgnoreCase).ToList();
    }

    static List<Destination> Windows() {
        var result = new List<Destination>();
        int own;
        using(var p=Process.GetCurrentProcess())own=p.Id;
        EnumWindows(delegate(IntPtr h,IntPtr unused) {
            int id;
            GetWindowThreadProcessId(h,out id);
            if(id==own || !IsWindowVisible(h) || GetWindow(h,4)!=IntPtr.Zero || (GetWindowLong(h,-20)&0x80)!=0)return true;
            var text=new System.Text.StringBuilder(512);
            if(GetWindowText(h,text,text.Capacity)>0)
                result.Add(new Destination {Name=text.ToString(),Window=new Target{Id=id,Handle=h}});
            return true;
        },IntPtr.Zero);
        return result;
    }

    readonly Dictionary<string,ImageSource> shortcutCache = new Dictionary<string,ImageSource>();
    readonly System.Threading.SemaphoreSlim decoders = new System.Threading.SemaphoreSlim(2);
    async void ShowIcon(ContentControl target, string file, int version) {
        await decoders.WaitAsync();
        try {
            if (version != resultVersion || !IsVisible) return;
            ImageSource image;
            if (!shortcutCache.TryGetValue(file,out image)) {
                image = await Task.Run(() => ShortcutArt(file));
                if (image == null) return;
                if (shortcutCache.Count >= 160) shortcutCache.Remove(shortcutCache.Keys.First());
                shortcutCache[file] = image;
            }
            if (version == resultVersion)
                target.Content = new Image {Source=image,Width=23,Height=23,Stretch=Stretch.Uniform};
        } catch (Exception) { /* Keep the native glyph when the shortcut cannot supply artwork. */ }
        finally { decoders.Release(); }
    }


    int resultVersion;
    Button DockIcon(string label,string glyph,string exe) {
        var b=Button(label,()=>RunFile(exe));
        b.Content=Symbol(glyph,23,Ink);
        b.Padding=new Thickness(14,12,14,12);
        b.Margin=new Thickness(3,0,3,0);
        b.ToolTip=label;
        return b;
    }
    protected override async void LayoutContent() {
        int current=generation;
        updateWindows=null;
        var dock=Row();
        dock.Children.Add(DockIcon("Files","\uE8B7","glaze-files.exe"));
        dock.Children.Add(DockIcon("Capture","\uE722","glaze-capture.exe"));
        dock.Children.Add(DockIcon("Photos","\uEB9F","glaze-photos.exe"));
        dock.Children.Add(DockIcon("Media","\uE768","glaze-media.exe"));
        dock.Children.Add(DockIcon("Task Manager","\uE9D9","glaze-tasks.exe"));
        dock.Children.Add(DockIcon("Settings","\uE713","glaze-settings.exe"));
        dock.Children.Add(DockIcon("Performance","\uE9D2","glaze-performance.exe"));
        var shelf=Panel(dock,7);shelf.HorizontalAlignment=HorizontalAlignment.Center;
        shelf.Margin=new Thickness(0,18,0,0);
        Attach(page,shelf,Dock.Bottom);
        var title=new DockPanel {Margin=new Thickness(0,8,0,24)};
        var clock=Text("",42,Ink,0,0,true);
        var date=Text("",16,Soft,18);
        refresh=()=>{
            var now=fixture?new DateTime(2026,12,21,10,42,0):DateTime.Now;
            clock.Text=now.ToString("t");
            date.Text=now.ToString("dddd, MMMM d");
        };
        refresh();pulse.Interval=TimeSpan.FromSeconds(10);
        if (!fixture)pulse.Start();
        Attach(title,clock,Dock.Left);
        Attach(title,Button("Refresh",Rebuild,"\uE72C"),Dock.Right);
        if(session!=null) {
            Attach(title,Primary("Return to Windows",()=>Workspace.Return(session),"\uE72B"),Dock.Right);
            date.ToolTip="Ctrl+Alt+Home for Glaze    /    Ctrl+Alt+End for Windows";
        } else if(fixture || Workspace.OnDefault) {
            var start=Primary(workspace!=null && workspace.Running?"Resume session":"Start session",delegate{});
            start.Click+=delegate{StartSession(start);};
            Attach(title,start,Dock.Right);
        }
        title.Children.Add(date);
        Attach(page,title,Dock.Top);
        var grid=new System.Windows.Controls.Primitives.UniformGrid {Columns=3,VerticalAlignment=VerticalAlignment.Top};
        var viewport=Scroller(grid);
        var destinations=new List<Destination>();
        int position=0; string query="";
        List<Destination> shown=new List<Destination>();
        var footer=Row();footer.HorizontalAlignment=HorizontalAlignment.Center;
        var count=Text("",12,Soft,14);
        Action draw=null;
        const int batch=12;
        var back=Button("Previous",()=>{position-=batch;draw();viewport.ScrollToTop();});
        var next=Button("Next",()=>{position+=batch;draw();viewport.ScrollToTop();});
        footer.Children.Add(back); footer.Children.Add(count); footer.Children.Add(next);
        Action<Destination> launch=d=>{
            if(fixture)return;
            if(d.Window!=null)ActivateWindow(d.Window);
            else Open(d.File);
        };
        draw=()=>{
            resultVersion++;
            grid.Children.Clear();
            shown=destinations.Where(d=>d.Name.IndexOf(query,StringComparison.CurrentCultureIgnoreCase)>=0)
                .OrderBy(d=>d.Name.StartsWith(query,StringComparison.CurrentCultureIgnoreCase)?0:1).ToList();
            position=Math.Max(0,Math.Min(position,shown.Count-1));
            int first=position/batch*batch;
            back.IsEnabled=first>0;next.IsEnabled=first+batch<shown.Count;
            footer.Visibility=shown.Count>batch?Visibility.Visible:Visibility.Collapsed;
            count.Text=(first/batch+1)+" / "+((shown.Count+batch-1)/batch);
            for(int i=first;i<Math.Min(shown.Count,first+batch);i++) {
                var d=shown[i];
                var hit=Button(d.Name,()=>launch(d));
                hit.Height=75;hit.Margin=new Thickness(4);
                hit.Background=i==position?Chosen:Card;
                hit.HorizontalContentAlignment=HorizontalAlignment.Stretch;
                var row=new DockPanel();
                var icon=new ContentControl {Width=38, VerticalAlignment=VerticalAlignment.Center,
                    Content=Symbol(d.Window!=null?"\uE737":"\uE71D",20,Accent)};
                if(!fixture && d.File!=null) ShowIcon(icon,d.File,resultVersion);
                Attach(row,icon,Dock.Left);
                var stack=new StackPanel();
                stack.Children.Add(Text(d.Name,15,Ink,0,0,true));
                stack.Children.Add(Text(d.Window!=null?"Open window":"Application",12,Soft,0,2));
                row.Children.Add(stack);
                hit.Content=row;hit.ToolTip=d.Name;
                grid.Children.Add(hit);
            }
            message.Text=(shown.Count==0 ? "No matches" : shown.Count==1 ? "1 result" : shown.Count+" results")+
                "      /      Arrows to select      Enter to open      F11 for full screen";
        };
        var input=Search("Search programs and open windows",q=>{query=q;position=0;draw();viewport.ScrollToTop();});
        Attach(page,footer,Dock.Bottom);
        page.Children.Add(viewport);
        pageKey=e=>{
            if(e.Key==Key.F5) {Rebuild();e.Handled=true;return;}
            if(!input.IsKeyboardFocusWithin || shown.Count==0) return;
            if(e.Key==Key.Enter)Guard(()=>launch(shown[position]));
            else {
                int delta=e.Key==Key.Down?3:e.Key==Key.Up?-3:e.Key==Key.PageDown?batch:e.Key==Key.PageUp?-batch:
                    (input.Text.Length==0 || Keyboard.Modifiers==ModifierKeys.Control) && e.Key==Key.Right?1:
                    (input.Text.Length==0 || Keyboard.Modifiers==ModifierKeys.Control) && e.Key==Key.Left?-1:0;
                if (delta==0)return;
                position+=delta;draw();
                grid.UpdateLayout();
                ((FrameworkElement)grid.Children[position%batch]).BringIntoView();
            }
            e.Handled=true;
        };
        if(fixture) {
            foreach(var titleText in new[]{"Project notes","Documents","Photos","Calendar","Calculator","Terminal"})
                destinations.Add(new Destination {Name=titleText,Window=destinations.Count<2?new Target():null});
            draw();return;
        }
        message.Text="Loading programs\u2026";
        try {
            var programs=await Task.Run(()=>Programs());
            if(current!=generation)return;
            updateWindows=()=>{
                destinations.Clear();
                destinations.AddRange(Windows());
                destinations.AddRange(programs);
                draw();
            };
            updateWindows();
            FocusSearch();
            if(session!=null)message.Text="Ctrl+Alt+Home   Show desktop      /      Ctrl+Alt+End   Return to Windows";
        } catch(Exception ex) {if(current==generation)message.Text=ex.Message;}
    }
}
}
