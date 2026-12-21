using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Linq;
using System.IO;
using System.Runtime.InteropServices;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;

namespace Glaze {
sealed class Performance : EditableWindow {
    [STAThread] static int Main() { return Launch(() => new Performance(false)); }
    internal Performance(bool testing) : base("Glaze Performance",920,768,testing) {}
    static string Percent(double value) { return value < 0 ? "\u2014" : value.ToString("0.0") + "%"; }
    // A shared service host represents one allocation. Never sum that allocation per service.
    internal static Dictionary<int,string> ServiceHosts() {
        var names = new Dictionary<int,List<string>>();
        using (var search = new System.Management.ManagementObjectSearcher(
                "SELECT ProcessId, Name FROM Win32_Service WHERE State = 'Running'")) {
            search.Options.Timeout = TimeSpan.FromSeconds(6);
            using (var services = search.Get()) {
                foreach (System.Management.ManagementObject service in services) using (service) {
                    int id = Convert.ToInt32(service["ProcessId"]);
                    if (id <= 0) continue;
                    if (!names.ContainsKey(id)) names.Add(id,new List<string>());
                    names[id].Add((string)service["Name"]);
                }
            }
        }
        return names.ToDictionary(pair => pair.Key,pair => String.Join(", ",pair.Value.OrderBy(n => n)));
    }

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
    sealed class Reading {
        public double Pc,Glaze,Private,Resident,Hosts;
        public int Count;
        public static Reading From(Snapshot s,Dictionary<int,string> names) {
            var apps=s.Rows.Where(p=>p.Glaze).ToArray();
            var services=s.Rows.Where(p=>names.ContainsKey(p.Id) && p.Cpu>=0).ToArray();
            return new Reading{Pc=s.Cpu,Glaze=apps.Sum(p=>Math.Max(0,p.Cpu)),Resident=apps.Sum(p=>p.MiB),
                Private=apps.Sum(p=>p.PrivateBytes/1048576.0),Hosts=services.Sum(p=>p.Cpu),Count=services.Length};
        }
        public override string ToString() {
            return String.Format("PC {0:0.00}%    Glaze {1:0.00}%    {2:N0} MiB resident    {3:N0} MiB private    {4} service hosts  {5:0.00}%",
                Pc,Glaze,Resident,Private,Count,Hosts);
        }
    }
    Reading baseline, comparison;
    internal static string Summary(Snapshot sample) {
        var group = sample.Rows.Where(p => p.Glaze).ToArray();
        return String.Format("PC {0}   /   Glaze {1}   /   {2:N0} MiB",
            Percent(sample.Cpu),Percent(group.Sum(p => Math.Max(p.Cpu,0))),group.Sum(p => p.MiB));
    }
    async void Measure(Button source, TextBlock output) {
        int version = generation;
        source.IsEnabled = false;
        try {
            var roster=await Task.Run(()=>ServiceHosts());
            var prior = await Task.Run(() => Snapshot.Read(null,roster.Keys,false));
            for (int seconds=10; seconds>0; seconds--) {
                if (generation != version) return;
                source.Content = "Sampling " + seconds + " s";
                await Task.Delay(1000);
            }
            if (generation != version) return;
            var sample = await Task.Run(() => Snapshot.Read(prior,roster.Keys,false));
            if (generation != version) return;
            var report = Reading.From(sample,roster);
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


    sealed class Trend {
        readonly List<double> values = new List<double>();
        readonly TextBlock value;
        readonly Canvas plot;
        readonly Brush brush;
        readonly string unit;
        readonly double floor;
        public Trend(Panel parent,string label,Brush color,string suffix,double minimum) {
            unit=suffix; floor=minimum; brush=color;
            var column=new StackPanel();
            column.Children.Add(Text(label,13,Soft));
            value=Text("\u2014",25,Ink,0,4,true); column.Children.Add(value);
            plot=new Canvas {Height=69,Margin=new Thickness(0,8,0,2),ClipToBounds=true};
            plot.SizeChanged += delegate {Draw();};
            column.Children.Add(plot);
            var card=Panel(column,15);
            card.Margin=new Thickness(0,0,8,16);
            parent.Children.Add(card);
        }
        public void Push(double n) {
            if (n<0) return;
            value.Text=n.ToString(unit=="%"?"0.0":"N0")+unit;
            if (values.Count==30) values.RemoveAt(0);
            values.Add(n); Draw();
        }
        void Draw() {
            plot.Children.Clear();
            double w=plot.ActualWidth,h=plot.Height;
            if (w<10 || values.Count==0) return;
            double max=Math.Max(floor,values.Max()*1.12);
            for (int i=0; i<4; i++) plot.Children.Add(new System.Windows.Shapes.Line {
                X1=0,X2=w,Y1=h*i/3,Y2=h*i/3,Stroke=Line,StrokeThickness=1});
            var path=new System.Windows.Shapes.Polyline {Stroke=brush, StrokeThickness=2,
                StrokeLineJoin=PenLineJoin.Round};
            for (int i=0; i<values.Count; i++) path.Points.Add(new Point(
                (30-values.Count+i)*(w-6)/29+3, 3+(h-6)*(1-values[i]/max)));
            var fill=new System.Windows.Shapes.Polygon {Fill=brush, Opacity=0.10,
                Points=new PointCollection(path.Points)};
            fill.Points.Add(new Point(w-3,h)); fill.Points.Add(new Point(path.Points[0].X,h));
            plot.Children.Add(fill); plot.Children.Add(path);
            var dot=new System.Windows.Shapes.Ellipse {Width=6,Height=6,Fill=brush};
            var end=path.Points[path.Points.Count-1];
            Canvas.SetLeft(dot,end.X-3); Canvas.SetTop(dot,end.Y-3);
            plot.Children.Add(dot);
        }
    }

    protected override void LayoutContent() {
        var mast=new DockPanel { Margin=new Thickness(0,0,0,14) };
        Attach(mast,Button("Processes",() => RunFile("glaze-tasks.exe"),"\uE9D9"),Dock.Right);
        mast.Children.Add(Text("Performance",26,Ink,0,0,true));
        Attach(page,mast,Dock.Top);
        var graphs=new System.Windows.Controls.Primitives.UniformGrid { Rows=1, Margin=new Thickness(0,0,-8,0) };
        var pc=new Trend(graphs,"System CPU",Accent,"%",100);
        var localCpu=new Trend(graphs,"Glaze CPU",Paint("85DAC6",Ink),"%",2);
        var memory=new Trend(graphs,"Glaze working set",Paint("C5ACFF",Ink)," MiB",128);
        Attach(page,graphs,Dock.Top);
        var actions=new WrapPanel();
        var output=Text(Report(),13,Soft,0,6);
        var measure=Primary(MeasureLabel(), delegate {},"\uE916");
        measure.Click += delegate {Measure(measure,output);};
        actions.Children.Add(measure);
        var efficient=Button("Review efficiency mode",() => Apply("24 FPS, battery and fullscreen pauses, game pause and efficient power mode",
            Set("/engine/fps",24), Set("/pause_on_battery",true), Set("/pause_on_fullscreen",true),
            Set("/engine/during_games","pause"), Set("/system/power_mode","efficiency")));
        actions.Children.Add(efficient);
        var index=Button(IndexLabel(),delegate{});
        index.ToolTip="Review a build or cache folder for Windows Search content indexing";
        index.Click+=delegate { ReviewIndex(index); };
        actions.Children.Add(index);
        if (lastChange!=null) actions.Children.Add(Button("Undo last edit",()=>Apply("Undo")));
        actions.Children.Add(Button("Startup apps",()=>Open("ms-settings:startupapps")));
        Attach(page,actions,Dock.Top);
        Attach(page,output,Dock.Top);
        var header=new DockPanel {Margin=new Thickness(0,12,0,12)};
        var label=Text("Glaze processes",18,Ink,0,0,true);
        var toggle=Button("Windows services",delegate {});
        Attach(header,toggle,Dock.Right);
        header.Children.Add(label); Attach(page,header,Dock.Top);
        var rows = new StackPanel();
        page.Children.Add(Scroller(rows));
        var latest=(Snapshot)null;
        int version=generation;
        Dictionary<int,string> services=null;
        long serviceTime=0;
        Action render = () => {
            if (latest==null) return;
            rows.Children.Clear();
            var selected=latest.Rows.Where(s=>services==null ? s.Glaze :
                s.Born<=serviceTime && services.ContainsKey(s.Id)).OrderByDescending(s=>s.MiB);
            foreach (var s in selected) {
                var row=new DockPanel {Margin=new Thickness(0,5,12,5)};
                var size=Text(s.MiB.ToString("N1")+" MiB",14,Ink);size.Width=108;size.TextAlignment=TextAlignment.Right;
                var cpu=Text(Percent(s.Cpu),14,Soft);cpu.Width=85;cpu.TextAlignment=TextAlignment.Right;
                var pid=Text("PID "+s.Id,12,Soft,12);pid.Width=90;
                Attach(row,size,Dock.Right); Attach(row,cpu,Dock.Right); Attach(row,pid,Dock.Right);
                var name=Text(services==null ? s.Name : services[s.Id],14,Ink,2);
                name.ToolTip=name.Text;row.Children.Add(name);rows.Children.Add(row);
            }
            if(message.Text.StartsWith("Index ") || message.Text.StartsWith("Exclusions "))return;
            message.Text=services==null ? "Last 30 samples   /   2 s interval   /   Shared pages count toward each working set." :
                "Live CPU and memory per service host. Reopen to refresh the service roster.";
        };
        toggle.Click+=async delegate {
            if (services!=null) {
                services=null;label.Text="Glaze processes";toggle.Content="Windows services";render();return;
            }
            toggle.IsEnabled=false;
            try {
                serviceTime=DateTime.UtcNow.Ticks;
                var names=await Task.Run(()=>ServiceHosts());
                if (version!=generation)return;
                services=names;label.Text="Windows services";toggle.Content="Glaze processes";render();
            } catch(Exception e) {message.Text=e.Message;}
            finally {toggle.IsEnabled=true;}
        };
        bool pending=false;
        refresh=async ()=>{
            if (pending)return;
            var requested=services;
            pending=true;
            try {
                var data=fixture ? Snapshot.Fixture() : await Task.Run(()=>Snapshot.Read(latest,requested==null?null:requested.Keys,false));
                if (version!=generation)return;
                if(requested!=services)return;
                latest=data;
                var local=latest.Rows.Where(s=>s.Glaze).ToList();
                pc.Push(latest.Cpu);
                localCpu.Push(latest.Cpu<0 ? -1 : local.Sum(s=>Math.Max(0,s.Cpu)));
                memory.Push(local.Sum(s=>s.MiB));render();
            } catch(Exception e) {message.Text=e.Message;}
            finally {pending=false;}
        };
#if TOOL_TESTS
        if (fixture) for(int i=0;i<29;i++) {
            pc.Push(23+Math.Sin(i*0.9)*8+(i%5==3?17:0));
            localCpu.Push(1.8+Math.Cos(i*0.55)+(i%6==0?2:0));
            memory.Push(380+Math.Cos(i*0.45)*30);
        }
#endif
        refresh(); if(!fixture)pulse.Start();
    }
}
}
