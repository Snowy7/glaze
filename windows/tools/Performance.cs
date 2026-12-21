using System;
using System.Collections.Generic;
using System.Linq;
using System.IO;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Media;

namespace Glaze {
sealed partial class TaskManager {
    readonly string journal=Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
        "glaze","performance","indexing.json");
    string IndexLabel() {return File.Exists(journal)?"Restore content indexing":"Reduce indexing";}
    async void ReviewIndex(Button button) {
        if(fixture)return;
        button.IsEnabled=false;
        try {
            bool restore=File.Exists(journal);
            string folder=null;
            if(!restore)using(var dialog=new System.Windows.Forms.FolderBrowserDialog {
                Description="Choose a disposable build or cache folder. Direct files only.",ShowNewFolderButton=false
            }) {
                if(dialog.ShowDialog()!=System.Windows.Forms.DialogResult.OK)return;
                folder=dialog.SelectedPath;
            }
            var plan=await Task.Run(()=>restore?Indexing.Read(journal):Indexing.Review(folder));
            if(!IsVisible)return;
            if(plan.Ids.Count==0){message.Text="No eligible files or folders to change.";return;}
            string detail=String.Format("{0}\n\n{1} items     {2:N1} MiB\n\n",plan.Folder,plan.Ids.Count,plan.Bytes/1048576.0);
            detail+=restore?"Remove only the exclusions added by Glaze. Missing or replaced files are skipped.":
                "Ask Windows Search to skip content indexing for these items. This can remove text matches. Subfolders and the Windows service are left alone. You can undo this here after restarting Glaze.";
            if(MessageBox.Show(this,detail,restore?"Restore content indexing?":"Exclude these items from content indexing?",
                MessageBoxButton.OKCancel,MessageBoxImage.Question,MessageBoxResult.Cancel)!=MessageBoxResult.OK)return;
            await Task.Run(()=>{
                using(var gate=new System.Threading.Mutex(false,@"Local\Glaze.Performance.Indexing")) {
                    try {if(!gate.WaitOne(0))throw new IOException("Another change is in progress.");}
                    catch(System.Threading.AbandonedMutexException){}
                    try {if(restore)Indexing.Restore(journal,plan);else Indexing.Apply(journal,plan);}
                    finally {gate.ReleaseMutex();}
                }
            });
            message.Text=restore?"Index preferences restored for matching files.":"Exclusions saved. Use Restore content indexing to undo.";
        } catch(Exception ex) { MessageBox.Show(this,ex.Message,"Content indexing"); }
        finally {button.Content=IndexLabel();button.IsEnabled=true;}
    }
    internal sealed class Reading {
        public double Pc,Glaze,Private,Resident,Hosts;
        public int Count;
        public static Reading From(Snapshot s,Dictionary<int,string> names,long rosterTime) {
            var apps=s.Rows.Where(p=>p.Glaze).ToArray();
            var services=s.Rows.Where(p=>names.ContainsKey(p.Id) && p.Cpu>=0 && p.Born>0 && p.Born<=rosterTime).ToArray();
            return new Reading{Pc=s.Cpu,Glaze=apps.Sum(p=>Math.Max(0,p.Cpu)),Resident=apps.Sum(p=>p.MiB),
                Private=apps.Sum(p=>p.PrivateBytes/1048576.0),Hosts=services.Sum(p=>p.Cpu),Count=services.Length};
        }
        public override string ToString() {
            return String.Format("PC {0:0.00}%    Glaze {1:0.00}%    {2:N0} MiB resident    {3:N0} MiB private    {4} service hosts  {5:0.00}%",
                Pc,Glaze,Resident,Private,Count,Hosts);
        }
    }
    Reading baseline, comparison;
    async void Measure(Button source, TextBlock output) {
        if(fixture)return;
        int version = generation;
        source.IsEnabled = false;
        try {
            long rosterTime=DateTime.UtcNow.Ticks;
            var roster=await Task.Run(()=>ServiceHosts());
            var prior = await Task.Run(() => Snapshot.Read(null,roster.Keys,false));
            for (int seconds=10; seconds>0; seconds--) {
                if (generation != version || section!=Section.Glaze) return;
                source.Content = "Sampling " + seconds + " s";
                await Task.Delay(1000);
            }
            if (generation != version || section!=Section.Glaze) return;
            var sample = await Task.Run(() => Snapshot.Read(prior,roster.Keys,false));
            if (generation != version || section!=Section.Glaze) return;
            var report = Reading.From(sample,roster,rosterTime);
            if (baseline == null || comparison != null) {baseline=report; comparison=null;}
            else comparison=report;
            output.Text = Report();
        } catch (Exception ex) { if (version == generation) message.Text=ex.Message; }
        finally { source.IsEnabled = true; source.Content = MeasureLabel(); }
    }
    string MeasureLabel() {
        return baseline == null ? "Measure 10 s" : comparison == null ? "Compare 10 s" : "New baseline";
    }
    string Report() {
        if (baseline == null) return "Measure twice under the same workload to compare CPU and working set.";
        return "First     "+baseline+(comparison==null?"":"\nNext    "+comparison+
            String.Format("\nChange     Glaze CPU  {0:+0.00;-0.00;0.00} pp     Private  {1:+0.0;-0.0;0} MiB     Service CPU  {2:+0.00;-0.00;0.00} pp",
                comparison.Glaze-baseline.Glaze,comparison.Private-baseline.Private,comparison.Hosts-baseline.Hosts));
    }


    // One shared sample history survives page changes. Keep only aggregate numbers.
    sealed class Series {
        internal readonly string Name;
        internal readonly Brush Color;
        internal readonly Func<double,string> Format;
        internal readonly List<double> Values=new List<double>();
        internal readonly bool Percent;
        internal Series(string name,Brush color,Func<double,string> format,bool percent=false) {
            Name=name;Color=color;Format=format;Percent=percent;
        }
        internal void Add(double value) {
            if(Values.Count==30)Values.RemoveAt(0);
            Values.Add(value);
        }
        internal double Ceiling {get{return Percent?100:Math.Max(1,Values.Count==0?1:Values.Max()*1.12);}}
        internal string Value {get{return Values.Count==0?Snapshot.Unavailable:Format(Values.Last());}}
    }
    readonly Series cpu=new Series("CPU",AccentInk,Snapshot.Percent,true);
    readonly Series memory=new Series("Memory",MemoryInk,Snapshot.Percent,true);
    readonly Series storage=new Series("Disk",Success,Snapshot.Rate);
    readonly Series network=new Series("Network",Warning,Snapshot.Rate);
    readonly Series localCpu=new Series("Glaze CPU",AccentInk,Snapshot.Percent);
    readonly Series resident=new Series("Glaze working set",MemoryInk,n=>n.ToString("N1")+" MiB");
    void History(Snapshot sample) {
        cpu.Add(sample.Cpu);
        memory.Add(sample.MemoryLoad);
        storage.Add(sample.Disk);
        network.Add(sample.Network);
        var local=sample.Rows.Where(p=>p.Glaze).ToList();
        localCpu.Add(sample.Cpu<0?-1:local.Sum(p=>Math.Max(0,p.Cpu)));
        resident.Add(local.Sum(p=>p.MiB));
    }
    sealed class Plot : FrameworkElement {
        internal Series Source;
        internal bool Small;
        protected override void OnRender(DrawingContext dc) {
            var w=ActualWidth-6;var h=ActualHeight-6;
            if(w<1 || h<1)return;
            if(!Small) {
                var rule=new Pen(Line,1);
                for(int i=0;i<=4;i++)dc.DrawLine(rule,new Point(3,3+i*h/4),new Point(w+3,3+i*h/4));
                for(int i=0;i<=10;i++)dc.DrawLine(rule,new Point(3+i*w/10,3),new Point(3+i*w/10,h+3));
            }
            var series=Source.Values;
            var stroke=new Pen(Source.Color,Small?1.5:2) {LineJoin=PenLineJoin.Round};
            double max=Source.Ceiling;
            Point? previous=null;
            for(int i=0;i<series.Count;i++) {
                if(series[i]<0){previous=null;continue;}
                var point=new Point(3+w*(30-series.Count+i)/29,3+h*(1-series[i]/max));
                if(previous.HasValue) {
                    var a=previous.Value;
                    var fill=new StreamGeometry();
                    using(var path=fill.Open()) {
                        path.BeginFigure(a,true,true);
                        path.LineTo(point,true,false);
                        path.LineTo(new Point(point.X,h+3),true,false);
                        path.LineTo(new Point(a.X,h+3),true,false);
                    }
                    fill.Freeze();
                    dc.PushOpacity(.13);dc.DrawGeometry(Source.Color,null,fill);dc.Pop();
                    dc.DrawLine(stroke,a,point);
                }
                previous=point;
            }
            if(previous.HasValue)dc.DrawEllipse(Source.Color,null,previous.Value,2.8,2.8);
        }
    }
    Action ResourceStrip() {
        var strip=new UniformGrid {Rows=1,Margin=new Thickness(0,0,-10,15)};
        SizeChangedEventHandler adapt=delegate {
            strip.Visibility=ActualHeight<570?Visibility.Collapsed:Visibility.Visible;
        };
        strip.Loaded+=delegate {SizeChanged+=adapt;adapt(null,null);};
        strip.Unloaded+=delegate {SizeChanged-=adapt;};
        Action redraw=delegate {};
        foreach(var metric in new[]{cpu,memory,storage,network}) {
            var inner=new DockPanel();
            var text=new StackPanel();
            text.Children.Add(Text(metric.Name,13,Soft,0,0,true));
            var value=Text(metric.Value,19,metric.Color,0,1,true);
            text.Children.Add(value);
            Attach(inner,text,Dock.Left);
            var plot=new Plot{Source=metric,Small=true,Margin=new Thickness(8,6,0,2)};
            plot.SizeChanged+=delegate {plot.Opacity=plot.ActualWidth<38?0:1;};
            inner.Children.Add(plot);
            var tile=Command(metric.Name,()=>Navigate(Section.Performance));
            tile.Margin=new Thickness(0,0,10,0);
            tile.Padding=new Thickness(13,9,11,8);
            tile.HorizontalContentAlignment=HorizontalAlignment.Stretch;
            tile.Content=inner;
            tile.ToolTip="Open Performance";
            redraw+=()=>{
                value.Text=metric.Value;
                System.Windows.Automation.AutomationProperties.SetName(tile,metric.Name+" "+metric.Value+". Open Performance");
                plot.InvalidateVisual();
            };
            strip.Children.Add(tile);
        }
        Attach(content,strip,Dock.Top);
        return redraw;
    }
    Action Chart(Panel parent,Series series,Func<Snapshot,string> detail,bool shortChart=false) {
        var box=new DockPanel {MinHeight=shortChart?96:194};
        var top=new DockPanel();
        var value=Text(series.Value,shortChart?20:26,series.Color,0,0,true);
        Attach(top,value,Dock.Right);
        top.Children.Add(Text(series.Name,shortChart?14:17,Ink,0,0,true));
        Attach(box,top,Dock.Top);
        var caption=Text("",13,Soft);
        caption.Margin=new Thickness(0,8,0,0);
        Attach(box,caption,Dock.Bottom);
        var scale=Text("",12,Soft);scale.HorizontalAlignment=HorizontalAlignment.Right;
        Attach(box,scale,Dock.Top);
        var graph=new Plot {Source=series,Margin=new Thickness(-3,4,-3,0)};
        box.Children.Add(graph);
        var panel=Panel(box,shortChart?12:17);
        panel.Margin=new Thickness(0,0,12,12);
        parent.Children.Add(panel);
        return ()=>{
            value.Text=series.Value;
            if(latest!=null)caption.Text=detail(latest);
            caption.ToolTip=caption.Text;
            scale.Text=series.Values.Any(v=>v>=0)?series.Format(series.Ceiling):"";
            graph.InvalidateVisual();
        };
    }
    void PerformancePage() {
        var host=new DockPanel();
        var specs=Text("",13,Soft);
        Attach(host,specs,Dock.Top);
        var graphs=new UniformGrid {Columns=2,Rows=2,Margin=new Thickness(0,15,-12,0)};
        var update=Chart(graphs,cpu,s=>String.Format("{0:N0} processes     {1:N0} threads     {2:N0} handles",
            s.Rows.Count,s.Rows.Sum(p=>p.Threads),s.Rows.Sum(p=>(long)p.Handles)));
        update+=Chart(graphs,memory,s=>s.Physical==0?"Physical memory unavailable":String.Format(
            "{0:N1} GiB in use     {1:N1} GiB available",(s.Physical-s.Available)/1073741824.0,s.Available/1073741824.0));
        update+=Chart(graphs,storage,s=>"Read  "+Snapshot.Rate(s.DiskRead)+"     Write  "+Snapshot.Rate(s.DiskWrite));
        update+=Chart(graphs,network,s=>"Receive  "+Snapshot.Rate(s.Received)+"     Send  "+Snapshot.Rate(s.Sent));
        host.Children.Add(graphs);
        var scroll=Scroller(host);
        scroll.SizeChanged+=delegate {host.MinHeight=Math.Max(0,scroll.ActualHeight-2);};
        content.Children.Add(scroll);
        render=()=>{
            specs.Text=Environment.ProcessorCount+" logical processors     \u00b7     "+
                (latest==null || latest.Physical==0?"":(latest.Physical/1073741824.0).ToString("N1")+" GiB RAM     \u00b7     ")+
                "Last "+cpu.Values.Count+" readings";
            update();
        };
    }
    void GlazePage() {
        var graphs=new UniformGrid {Rows=1,Margin=new Thickness(0,0,-12,0)};
        var update=Chart(graphs,localCpu,s=>s.Rows.Count(p=>p.Glaze)+" Glaze processes",true);
        update+=Chart(graphs,resident,s=>s.Rows.Where(p=>p.Glaze).Sum(p=>p.PrivateBytes/1048576.0).ToString("N1")+" MiB private",true);
        Attach(content,graphs,Dock.Top);
        var actions=new WrapPanel();
        var output=Text(Report(),13,Soft,0,6);output.TextWrapping=TextWrapping.Wrap;
        var measure=Primary(MeasureLabel(),delegate{});
        if(Contrast)measure.Background=SystemColors.HighlightBrush;
        measure.Click+=delegate {Measure(measure,output);};
        actions.Children.Add(measure);
        actions.Children.Add(Command("Review efficiency mode",()=>Apply("24 FPS, battery and fullscreen pauses, game pause and efficient power mode",
            Set("/engine/fps",24), Set("/pause_on_battery",true), Set("/pause_on_fullscreen",true),
            Set("/engine/during_games","pause"), Set("/system/power_mode","efficiency"))));
        var index=Command(IndexLabel(),delegate{});
        index.ToolTip="Review a build or cache folder for Windows Search content indexing";
        index.Click+=delegate {ReviewIndex(index);};
        actions.Children.Add(index);
        if(lastChange!=null)actions.Children.Add(Command("Undo last edit",()=>Apply("Undo")));
        Attach(content,actions,Dock.Top);
        Attach(content,output,Dock.Top);
        var grid=ProcessTable();
        ShowTable(grid);
        render=()=>{
            update();
            if(latest!=null)grid.Sync(latest.Rows.Where(p=>p.Glaze));
        };
    }
}
}
