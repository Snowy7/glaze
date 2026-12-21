using System;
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
using Microsoft.Win32;
using Screen = System.Windows.Forms.Screen;

namespace Glaze {
sealed class CaptureWindow : ImageWindow {
    [STAThread] static int Main() { return Launch(() => new CaptureWindow(false)); }
    internal CaptureWindow(bool testing) : base("Glaze Capture",535,246,testing,18) {
        ResizeMode=ResizeMode.CanMinimize; MinHeight=245; MinWidth=430;
        screen=testing ? Screen.PrimaryScreen : Screen.FromPoint(System.Windows.Forms.Cursor.Position);
    }
    Screen screen;
    [DllImport("gdi32.dll")] static extern bool DeleteObject(IntPtr image);

    // Capture happens only after the user explicitly chooses a screen and mode.
    static BitmapSource ScreenPixels(System.Drawing.Rectangle bounds) {
        using (var bitmap = new System.Drawing.Bitmap(bounds.Width,bounds.Height,System.Drawing.Imaging.PixelFormat.Format24bppRgb)) {
            using (var g = System.Drawing.Graphics.FromImage(bitmap))
                g.CopyFromScreen(bounds.X,bounds.Y,0,0,bounds.Size);
            var handle = bitmap.GetHbitmap();
            try {
                var pixels = Imaging.CreateBitmapSourceFromHBitmap(handle,IntPtr.Zero,Int32Rect.Empty,BitmapSizeOptions.FromEmptyOptions());
                pixels.Freeze();
                return pixels;
            } finally { DeleteObject(handle); }
        }
    }
    [DllImport("user32.dll")] static extern bool SetWindowPos(IntPtr hwnd, IntPtr after, int x, int y, int width, int height, uint flags);

    BitmapSource Region(BitmapSource pixels, System.Drawing.Rectangle bounds) {
        var overlay = new Window { WindowStyle=WindowStyle.None, ResizeMode=ResizeMode.NoResize, Topmost=true,
            ShowInTaskbar=false, Background=Brushes.Black, Cursor=Cursors.Cross, Title="Select an area" };
        var canvas = new Canvas {Background=new ImageBrush(pixels){Stretch=Stretch.Fill}};
        var outline = new Border {BorderBrush=Brushes.White,BorderThickness=new Thickness(2),
            Background=new SolidColorBrush(Color.FromArgb(35,125,175,255)),Visibility=Visibility.Collapsed};
        var hint = Panel(Text("Drag to capture an area     Esc to cancel",15,Ink));
        Canvas.SetLeft(hint,24); Canvas.SetTop(hint,24);
        canvas.Children.Add(hint); canvas.Children.Add(outline);
        overlay.Content = canvas;
        overlay.SourceInitialized += delegate {
            SetWindowPos(new WindowInteropHelper(overlay).Handle,new IntPtr(-1),bounds.X,bounds.Y,bounds.Width,bounds.Height,0);
        };
        BitmapSource result = null;
        Point origin = new Point();
        overlay.KeyDown += (s,e) => {if (e.Key==Key.Escape) overlay.Close();};
        bool closing=false;
        overlay.Closing += delegate { closing=true; };
        overlay.Deactivated += delegate { if (!closing && overlay.IsVisible) overlay.Close(); };
        canvas.MouseLeftButtonDown += (s,e) => {
            origin=e.GetPosition(canvas); canvas.CaptureMouse();
            outline.Visibility=Visibility.Visible; hint.Visibility=Visibility.Collapsed;
        };
        Func<Point,Rect> area = p => new Rect(origin,new Point(Math.Max(0, Math.Min(p.X,canvas.ActualWidth)),
            Math.Max(0,Math.Min(p.Y,canvas.ActualHeight))));
        canvas.MouseMove += (s,e) => {
            if (!canvas.IsMouseCaptured) return;
            var rect = area(e.GetPosition(canvas));
            Canvas.SetLeft(outline,rect.Left); Canvas.SetTop(outline,rect.Top);
            outline.Width=rect.Width; outline.Height=rect.Height;
        };
        canvas.MouseLeftButtonUp += (s,e) => {
            if (!canvas.IsMouseCaptured) return;
            var rect = area(e.GetPosition(canvas)); canvas.ReleaseMouseCapture();
            if (rect.Width>=2 && rect.Height>=2)
                result = Crop(pixels,rect,canvas.ActualWidth,canvas.ActualHeight);
            overlay.Close();
        };
        overlay.ShowDialog();
        return result;
    }
    internal static BitmapSource Crop(BitmapSource source, Rect area, double width, double height) {
        double sx = source.PixelWidth / width, sy = source.PixelHeight / height;
        int x = (int)(area.Left*sx), y = (int)(area.Top*sy);
        var rect = new Int32Rect(x,y,Math.Min(source.PixelWidth,(int)Math.Ceiling(area.Right*sx))-x,
            Math.Min(source.PixelHeight,(int)Math.Ceiling(area.Bottom*sy))-y);
        // Copy just the selection so discarded screen pixels aren't kept in the viewer.
        var copy = new WriteableBitmap(new CroppedBitmap(source,rect));
        copy.Freeze();
        return copy;
    }
    int delay;
    bool waiting, cancelled;
    async void Take(bool region) {
        if (fixture || waiting) return;
        try {
            waiting=true;cancelled=false;
            for(int i=delay;i>0;i--) {
                message.Text="Capturing in "+i+" s     /     Esc to cancel";
                await Task.Delay(1000);
                if(cancelled || !IsVisible)return;
            }
            Hide();
            await Task.Delay(250);
            var bounds=screen.Bounds;
            var pixels=ScreenPixels(bounds);
            var result=region ? Region(pixels,bounds) : pixels;
            if (result==null) return;
            photo=result;
            Height=Math.Min(530,SystemParameters.WorkArea.Height);
            Rebuild();
        } catch(Exception ex) {message.Text=ex.Message;}
        finally { waiting=false; if(!IsVisible && !cancelled && !Dispatcher.HasShutdownStarted){Show();Activate();} }
    }
    // Pass the selected pixels directly to the viewer without modifying the clipboard.
    internal static Process PipeToPhotos(BitmapSource source) {
        var info=new ProcessStartInfo(Path.Combine(Home,"glaze-photos.exe"),"--capture") {
            UseShellExecute=false,RedirectStandardInput=true,CreateNoWindow=true
        };
        // WPF's encoder needs a seekable stream. Prepare it before starting the viewer.
        using(var data=new MemoryStream()) {
            WritePng(source,data);
            data.Position=0;
            var child=Process.Start(info);
            try {
                using(var pipe=child.StandardInput.BaseStream) data.CopyTo(pipe);
                return child;
            } catch { child.Dispose(); throw; }
        }
    }
    async void SendToPhotos() {
        try {
            var source=photo;
            await Task.Run(()=>PipeToPhotos(source).Dispose());
            message.Text="Sent to Photos.";
        } catch(Exception e) {message.Text=e.Message;}
    }
    protected override void LayoutContent() {
        pageKey=e=>{ if(e.Key==Key.Escape) { if(waiting){cancelled=true;message.Text="Cancelled";}else Close(); e.Handled=true; } };
        if(photo==null) {
            Attach(page,Text("Take a screenshot",21,Ink,0,2,true),Dock.Top);
            var monitors=new WrapPanel {Margin=new Thickness(0,12,0,10)};
            var attached=Screen.AllScreens;
            if(!attached.Any(s=>s.DeviceName==screen.DeviceName)) screen=Screen.PrimaryScreen;
            int i=0;
            foreach(var s in attached) {
                var b=Button("Display "+(++i),()=>{screen=s; Rebuild();},"\uE7F4");
                if(s.DeviceName==screen.DeviceName) { b.Background=Chosen; b.Foreground=AccentInk; }
                monitors.Children.Add(b);
            }
            var row=new DockPanel();
            var timer=Button(delay==0?"No delay":delay+" seconds",()=>{
                if(waiting)return;
                delay=delay==0?3:delay==3?5:delay==5?10:0;
                Rebuild();
            },"\uE916");
            timer.ToolTip="Delay capture by 3, 5 or 10 seconds";
            timer.Margin=new Thickness(0,12,0,10);
            Attach(row,timer,Dock.Right);
            row.Children.Add(monitors);
            Attach(page,row,Dock.Top);
            var modes=new System.Windows.Controls.Primitives.UniformGrid {Rows=1};
            var area=Primary("Select an area",()=>Take(true),"\uE8C6");
            var whole=Button("Full display",()=>Take(false),"\uE7F4");
            area.IsDefault=true;
            modes.Children.Add(area);modes.Children.Add(whole);page.Children.Add(modes);
            message.Text=screen.Bounds.Width+" \u00d7 "+screen.Bounds.Height+" px     /     Enter to select     Esc to cancel";
        } else {
            var bar=new WrapPanel{Margin=new Thickness(0,0,0,12)};
            bar.Children.Add(Primary("Copy",()=>{Clipboard.SetImage(photo);message.Text="Copied.";}, "\uE8C8"));
            bar.Children.Add(Button("Save as",SaveCopy));
            bar.Children.Add(Button("Open in Photos",SendToPhotos));
            bar.Children.Add(Button("New",()=>{photo=null;Height=246;Rebuild();},"\uE710"));
            Attach(page,bar,Dock.Top);
            page.Children.Add(Panel(new Image{Source=photo,Stretch=Stretch.Uniform},5));
            message.Text=photo.PixelWidth+" \u00d7 "+photo.PixelHeight+" px     /     In memory until you save or copy";
        }
    }
}
}
