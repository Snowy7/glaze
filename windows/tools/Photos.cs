using System;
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

namespace Glaze {
sealed class Photos : ImageWindow {
    [STAThread] static int Main(string[] args) {
        return Launch(() => new Photos(false,args.Length>0 ? args[0] : null));
    }
    internal Photos(bool testing,string initial=null) : base("Glaze Photos",1060,728,testing,14) {
        Background=Paint("0D0E11",SystemColors.WindowBrush);
        AllowDrop=true;
        Drop+=(s,e)=>{
            var paths=e.Data.GetData(DataFormats.FileDrop) as string[];
            if(paths!=null && paths.Length>0 && Extensions.Contains(Path.GetExtension(paths[0]),StringComparer.OrdinalIgnoreCase))
                OpenImage(paths[0]);
        };
        if(initial!=null) Loaded+=delegate { if(initial=="--capture") ReadCapture(); else OpenImage(initial); };
    }
    async void ReadCapture() {
        int request=++imageRequest;
        message.Text="Opening capture\u2026";
        try {
            var source=await Task.Run(()=>{
                using(var pipe=Console.OpenStandardInput())
                using(var data=new MemoryStream()) {
                    byte[] chunk=new byte[65536]; int count;
                    while ((count=pipe.Read(chunk,0,chunk.Length))>0) {
                        if(data.Length+count>256L*1024*1024) throw new InvalidDataException("Image too large.");
                        data.Write(chunk,0,count);
                    }
                    data.Position=0;
                    return Decode(data);
                }
            });
            if (request!=imageRequest || !IsVisible) return;
            original=photo=source; photoFile=null; zoom=0; siblings=new string[0]; Rebuild();
        } catch(Exception e) {message.Text=e.Message;}
    }
    string[] siblings = new string[0];
    int imageRequest;
    double zoom;
    BitmapSource original;
    // Convert the drag from the fitted image (including letterboxing) to source pixels.
    internal static Int32Rect PixelArea(Rect drag,double width,double height,int px,int py) {
        double k=Math.Min(width/px,height/py);
        if(k<=0 || drag.IsEmpty)return Int32Rect.Empty;
        var frame=new Rect((width-px*k)/2,(height-py*k)/2,px*k,py*k);
        drag.Intersect(frame);
        if(drag.IsEmpty || drag.Width<2 || drag.Height<2)return Int32Rect.Empty;
        int left=Math.Max(0,(int)Math.Floor((drag.Left-frame.Left)/k));
        int top=Math.Max(0,(int)Math.Floor((drag.Top-frame.Top)/k));
        int right=Math.Min(px,(int)Math.Ceiling((drag.Right-frame.Left)/k));
        int bottom=Math.Min(py,(int)Math.Ceiling((drag.Bottom-frame.Top)/k));
        return new Int32Rect(left,top,right-left,bottom-top);
    }
    internal void CropMode() {
        page.Children.Clear();
        var commands=Row();
        var finish=Primary("Apply crop",delegate{});
        finish.IsEnabled=false;
        commands.Children.Add(finish);
        commands.Children.Add(Button("Cancel",Rebuild));
        commands.Margin=new Thickness(0,0,0,12);
        Attach(page,commands,Dock.Top);
        var area=new Grid{Background=Brushes.Black,Cursor=Cursors.Cross};
        area.Children.Add(new Image{Source=photo,Stretch=Stretch.Uniform});
        var layer=new Canvas{IsHitTestVisible=false,ClipToBounds=true};
        var box=new System.Windows.Shapes.Rectangle{Stroke=Brushes.White,StrokeThickness=2,
            Fill=new SolidColorBrush(Color.FromArgb(60,126,187,255))};
        layer.Children.Add(box);area.Children.Add(layer);page.Children.Add(area);
        var origin=new Point();
        var selected=Int32Rect.Empty;
        area.MouseLeftButtonDown+=(s,e)=>{origin=e.GetPosition(area);area.CaptureMouse();};
        area.MouseMove+=(s,e)=>{
            if(!area.IsMouseCaptured)return;
            var rect=new Rect(origin,e.GetPosition(area));
            selected=PixelArea(rect,area.ActualWidth,area.ActualHeight,photo.PixelWidth,photo.PixelHeight);
            finish.IsEnabled=!selected.IsEmpty;
            box.Width=rect.Width;box.Height=rect.Height;
            Canvas.SetLeft(box,rect.Left);Canvas.SetTop(box,rect.Top);
            message.Text=selected.IsEmpty?"Drag across the image":selected.Width+" × "+selected.Height+" px";
        };
        area.MouseLeftButtonUp+=delegate{area.ReleaseMouseCapture();};
        area.SizeChanged+=delegate{box.Width=box.Height=0;finish.IsEnabled=false;selected=Int32Rect.Empty;};
        Action apply=()=>{
            if(selected.IsEmpty)return;
            photo=new CroppedBitmap(photo,selected);photo.Freeze();zoom=0;Rebuild();
        };
        finish.Click+=delegate{Guard(apply);};
        pageKey=e=>{
            if(e.Key==Key.Escape)Rebuild();
            else if(e.Key==Key.Enter)Guard(apply);
            else return;
            e.Handled=true;
        };
        message.Text="Drag a rectangle      /      Enter to crop      /      Esc to cancel";
    }
    static readonly string[] Extensions = {".png",".jpg",".jpeg",".bmp",".gif",".tif",".tiff"};
    internal static BitmapSource ReadImage(string path) {
        using (var input = new FileStream(path,FileMode.Open,FileAccess.Read,FileShare.ReadWrite | FileShare.Delete)) {
            return Decode(input);
        }
    }
    static BitmapSource Decode(Stream input) {
            var probe = BitmapDecoder.Create(input,BitmapCreateOptions.DelayCreation,BitmapCacheOption.None).Frames[0];
            if ((long)probe.PixelHeight * probe.PixelWidth > 64000000)
                throw new InvalidDataException("This image is larger than 64 megapixels. Open the original with its default viewer.");
            input.Position = 0;
            var image = new BitmapImage();
            image.BeginInit(); image.CacheOption=BitmapCacheOption.OnLoad; image.StreamSource=input; image.EndInit();
            image.Freeze();
            return image;
    }
    internal async void OpenImage(string file) {
        int request=++imageRequest;
        int current=generation;
        message.Text="Opening image\u2026";
        try {
            file = Path.GetFullPath(file);
            var decoded=await Task.Run(() => ReadImage(file));
            if (request!=imageRequest || current!=generation) return;
            original=photo=decoded; photoFile=file; zoom=0;
            Rebuild();
            if (siblings.Contains(file)) return;
            siblings=new[]{file};
            string folder=Path.GetDirectoryName(file);
            var paths=await Task.Run(() => Directory.EnumerateFiles(folder)
                .Where(p => Extensions.Contains(Path.GetExtension(p),StringComparer.OrdinalIgnoreCase))
                .Take(10000).OrderBy(p => p,StringComparer.CurrentCultureIgnoreCase).ToArray());
            if (request==imageRequest && photoFile==file && paths.Contains(file)) {
                siblings=paths;
                if (IsVisible) Rebuild();
            }
        } catch (Exception ex) { if (generation==current && request==imageRequest) message.Text=ex.Message; }
    }
    void Browse() {
        var dialog = new OpenFileDialog {Filter="Images|*.png;*.jpg;*.jpeg;*.bmp;*.gif;*.tif;*.tiff",CheckFileExists=true};
        if (dialog.ShowDialog(this)==true) OpenImage(dialog.FileName);
    }
    protected override void LayoutContent() {
        Title=photo==null ? "Glaze Photos" : (photoFile==null ? "Screenshot" : Path.GetFileName(photoFile))+"  \u2014  Glaze Photos";
        var actions=new WrapPanel { HorizontalAlignment=HorizontalAlignment.Center,Margin=new Thickness(0,0,0,12) };
        actions.Children.Add(Button("Open",Browse,"\uE8B7"));
        pageKey=e=>{if(e.Key==Key.O && Keyboard.Modifiers==ModifierKeys.Control){Guard(Browse);e.Handled=true;}};
        if (photo==null) {
            var empty=new StackPanel{VerticalAlignment=VerticalAlignment.Center,HorizontalAlignment=HorizontalAlignment.Center};
            empty.Children.Add(Symbol("\uEB9F",56,Accent));
            empty.Children.Add(Text("Drop an image here",24,Ink,0,12,true));
            var open=Primary("Open image",Browse,"\uE8B7");
            open.HorizontalAlignment=HorizontalAlignment.Center;
            empty.Children.Add(open);page.Children.Add(empty);
            message.Text="Ctrl+O    Open      /      Left and right    Browse folder      /      F11    Full screen";
            return;
        }
        Attach(page,actions,Dock.Top);
        Action<int> step = n => {
            if (siblings.Length < 2) return;
            int index=Array.IndexOf(siblings,photoFile);
            OpenImage(siblings[(index+n+siblings.Length)%siblings.Length]);
        };
        if (siblings.Length>1) {
            actions.Children.Add(Button("Previous",() => step(-1)));
            actions.Children.Add(Button("Next",() => step(1)));
        }
        var image = new Image {Source=photo,Stretch=Stretch.Uniform};
        RenderOptions.SetBitmapScalingMode(image,BitmapScalingMode.HighQuality);
        var scroll = Scroller(image);
        Action<double> scale = value => {
            zoom=value==0 ? 0 : Math.Max(0.1,Math.Min(8,value));
            scroll.HorizontalScrollBarVisibility=scroll.VerticalScrollBarVisibility=
                zoom==0 ? ScrollBarVisibility.Disabled : ScrollBarVisibility.Auto;
            image.Width=zoom==0 ? Double.NaN : photo.PixelWidth*zoom;
            image.Height=zoom==0 ? Double.NaN : photo.PixelHeight*zoom;
            message.Text=photo.PixelWidth+" × "+photo.PixelHeight+" px      /      "+(zoom==0?"Fit to window":zoom.ToString("P0"))+
                (siblings.Length>1 ? "      /      "+(Array.IndexOf(siblings,photoFile)+1)+" of "+siblings.Length : "");
        };
        Func<double> factor = () => zoom==0 ? Math.Min(scroll.ActualWidth/photo.PixelWidth,scroll.ActualHeight/photo.PixelHeight) : zoom;
        scale(zoom);
        actions.Children.Add(Button("Fit",() => scale(0)));
        actions.Children.Add(Button("\u2212",() => scale(factor()/1.25)));
        actions.Children.Add(Button("+",() => scale(factor()*1.25)));
        if(original==null)original=photo;
        actions.Children.Add(Button("Crop",CropMode));
        if(photo!=original)actions.Children.Add(Button("Reset",()=>{photo=original;zoom=0;Rebuild();}));
        actions.Children.Add(Button("Rotate",() => {photo=new TransformedBitmap(photo,new RotateTransform(90));Rebuild();}));
        Action copy = () => {Clipboard.SetImage(photo); message.Text="Copied image."; };
        actions.Children.Add(Button("Copy",copy));
        actions.Children.Add(Button("Save as",SaveCopy));
        actions.Children.Add(Button("Close image",() => {
            imageRequest++; original=photo=null; photoFile=null; siblings=new string[0]; zoom=0;
            Rebuild();
        }));
        scroll.PreviewMouseWheel += (s,e) => {
            if (Keyboard.Modifiers!=ModifierKeys.Control) return;
            scale(factor() * (e.Delta>0 ? 1.25 : 0.8)); e.Handled=true;
        };
        pageKey = e => {
            if (e.Key==Key.Left || e.Key==Key.Right) {step(e.Key==Key.Left ? -1 : 1);e.Handled=true;}
            if (Keyboard.Modifiers!=ModifierKeys.Control) return;
            if (e.Key==Key.O) Guard(Browse);
            else if (e.Key==Key.S) Guard(SaveCopy);
            else if (e.Key==Key.C) Guard(copy);
            else return;
            e.Handled=true;
        };
        page.Children.Add(scroll);
    }
}
}
