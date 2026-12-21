// Build-only icon painter. Multi-resolution icon resources keep Start, the dock
// and the native title bar recognizable without shipping a font dependency.
using System;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.Drawing.Imaging;
using System.IO;

public static class GlazeAppIcons {
    static Color Ink(string hex) { return ColorTranslator.FromHtml("#"+hex); }
    static byte[] Frame(string name,string top,string bottom,int px) {
        using(var bitmap=new Bitmap(px,px,PixelFormat.Format32bppArgb))
        using(var g=Graphics.FromImage(bitmap))
        using(var bg=new LinearGradientBrush(new RectangleF(0,0,64,64),Ink(top),Ink(bottom),65f))
        using(var outline=new Pen(Color.White,4))
        using(var shape=new GraphicsPath())
        using(var data=new MemoryStream()) {
            g.ScaleTransform(px/64f,px/64f);
            g.SmoothingMode=SmoothingMode.AntiAlias;
            shape.AddArc(2,2,28,28,180,90); shape.AddArc(34,2,28,28,270,90);
            shape.AddArc(34,34,28,28,0,90); shape.AddArc(2,34,28,28,90,90);
            shape.CloseFigure();
            g.FillPath(bg,shape);
            outline.LineJoin=LineJoin.Round;
            outline.StartCap=outline.EndCap=LineCap.Round;
            if(name=="desktop") {
                g.DrawRectangle(outline,13,16,38,26);
                g.DrawLine(outline,32,42,32,49);g.DrawLine(outline,23,49,41,49);
            } else if(name=="tasks") {
                g.FillRectangle(Brushes.White,15,30,8,18);
                g.FillRectangle(Brushes.White,28,16,8,32);
                g.FillRectangle(Brushes.White,41,23,8,25);
            } else if(name=="performance") {
                g.DrawLines(outline,new[]{new Point(11,34),new Point(20,34),new Point(27,16),
                    new Point(36,49),new Point(43,28),new Point(47,34),new Point(53,34)});
            } else if(name=="capture") {
                for(int i=0;i<4;i++) {
                    double a=i*Math.PI/2, c=Math.Cos(a),s=Math.Sin(a);
                    PointF corner=new PointF(32+(float)(18*c),32+(float)(18*s));
                    g.DrawLines(outline,new[]{new PointF(corner.X-(float)(10*s),corner.Y+(float)(10*c)),
                        new PointF(corner.X-(float)(18*s),corner.Y+(float)(18*c)),
                        new PointF(corner.X-(float)(18*s+10*c),corner.Y+(float)(18*c-10*s))});
                }
                g.FillEllipse(Brushes.White,25,25,14,14);
            } else if(name=="settings") {
                g.DrawEllipse(outline,19,19,26,26);g.FillEllipse(Brushes.White,28,28,8,8);
                for(int i=0;i<8;i++) {
                    double a=i*Math.PI/4;
                    g.DrawLine(outline,32+(float)(Math.Cos(a)*14),32+(float)(Math.Sin(a)*14),
                        32+(float)(Math.Cos(a)*19),32+(float)(Math.Sin(a)*19));
                }
            } else if(name=="media") {
                g.FillPolygon(Brushes.White,new[]{new Point(23,14),new Point(51,32),new Point(23,50)});
            } else if(name=="photos") {
                g.FillEllipse(Brushes.White,15,15,11,11);
                g.FillPolygon(Brushes.White,new[]{new Point(11,47),new Point(24,30),new Point(30,37),
                    new Point(40,22),new Point(54,47)});
            } else throw new ArgumentException(name);
            bitmap.Save(data,ImageFormat.Png);return data.ToArray();
        }
    }
    public static void Write(string path,string key,string top,string bottom) {
        int[] sizes={16,24,32,48,64,128,256};
        using(var writer=new BinaryWriter(File.Create(path))) {
            writer.Write((short)0);writer.Write((short)1);writer.Write((short)sizes.Length);
            int start=6+sizes.Length*16;
            var frames=new byte[sizes.Length][];
            for(int i=0;i<frames.Length;i++) {
                frames[i]=Frame(key,top,bottom,sizes[i]);
                writer.Write((byte)sizes[i]);writer.Write((byte)sizes[i]);writer.Write((short)0);
                writer.Write((short)1);writer.Write((short)32);writer.Write(frames[i].Length);writer.Write(start);
                start+=frames[i].Length;
            }
            foreach(var frame in frames)writer.Write(frame);
        }
    }
}
