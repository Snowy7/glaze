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
abstract class ImageWindow : GlazeWindow {
    protected ImageWindow(string title,double width,double height,bool fixture,double inset)
        : base(title,width,height,fixture,inset) {}
    internal BitmapSource photo;
    internal string photoFile = null;
    internal static void WritePng(BitmapSource source, Stream stream) {
        var encoder=new PngBitmapEncoder();
        encoder.Frames.Add(BitmapFrame.Create(source)); encoder.Save(stream);
    }
    // Finish encoding before replacing an existing image. Same-directory renames stay on the volume.
    internal static void SavePng(BitmapSource source, string path) {
        var temporary=Path.Combine(Path.GetDirectoryName(path),".glaze-"+Guid.NewGuid().ToString("N")+".tmp");
        bool replace=File.Exists(path);
        using (var stream=new FileStream(temporary,FileMode.CreateNew,FileAccess.Write,FileShare.None)) {
            try { WritePng(source,stream); stream.Flush(true); }
            catch { stream.Dispose(); File.Delete(temporary); throw; }
        }
        try {
            if (replace) File.Replace(temporary,path,null);
            else File.Move(temporary,path);
        } finally { if (File.Exists(temporary)) File.Delete(temporary); }
    }
    internal void SaveCopy() {
        var dialog = new SaveFileDialog {Filter="PNG image|*.png",DefaultExt=".png",OverwritePrompt=true,
            FileName=photoFile==null ? DateTime.Now.ToString("'Glaze 'yyyy-MM-dd HH-mm-ss") :
                Path.GetFileNameWithoutExtension(photoFile) + " copy"};
        if (dialog.ShowDialog(this)!=true) return;
        if (String.Equals(dialog.FileName,photoFile,StringComparison.OrdinalIgnoreCase))
            throw new InvalidOperationException("Choose a different name to keep the original.");
        SavePng(photo,dialog.FileName);
        message.Text="Saved " + Path.GetFileName(dialog.FileName);
    }
}
}
