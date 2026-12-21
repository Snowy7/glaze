using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Management;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Controls;
using Microsoft.Win32;

namespace Glaze {
sealed partial class TaskManager {
    internal sealed class Service {
        public string Name {get;set;}
        public string Display {get;set;}
        public string State {get;set;}
        public string Mode {get;set;}
        public string User {get;set;}
        public int Id {get;set;}
        public string Pid {get{return Id>0?Id.ToString():Snapshot.Unavailable;}}
        public long AsOf;
        public Sample Host(Snapshot snapshot) {
            return snapshot==null?null:snapshot.Rows.FirstOrDefault(p=>p.Id==Id && p.Born>0 && p.Born<=AsOf);
        }
    }
    internal sealed class Startup {
        public string Name {get;set;}
        public string Location {get;set;}
        public string Scope {get;set;}
        public string Source {get;set;}
    }
    sealed class Account {
        public string Name {get;set;}
        public int Processes {get;set;}
        public double Cpu {get;set;}
        public double IO {get;set;}
        public long Memory {get;set;}
        public string Load {get{return Snapshot.Percent(Cpu);}}
        public string Rate {get{return Snapshot.Rate(IO);}}
        public string Resident {get{return (Memory/1048576.0).ToString("N1")+" MiB";}}
    }
    internal static List<Service> ReadServices() {
        long asOf=DateTime.UtcNow.Ticks;
        var rows=new List<Service>();
        using(var search=new ManagementObjectSearcher("SELECT ProcessId,Name,DisplayName,State,StartMode,StartName FROM Win32_Service")) {
            search.Options.Timeout=TimeSpan.FromSeconds(6);
            using(var results=search.Get())foreach(ManagementObject s in results)using(s) {
                rows.Add(new Service {AsOf=asOf,Id=Convert.ToInt32(s["ProcessId"]),Name=(string)s["Name"],
                    Display=(string)s["DisplayName"],State=(string)s["State"],Mode=(string)s["StartMode"],User=(string)s["StartName"]});
            }
        }
        return rows;
    }
    // Each host contributes once, even when many services run in it.
    internal static Dictionary<int,string> ServiceHosts() {
        return ReadServices().Where(s=>s.State=="Running" && s.Id>0).GroupBy(s=>s.Id)
            .ToDictionary(g=>g.Key,g=>String.Join(", ",g.Select(s=>s.Name).OrderBy(n=>n)));
    }
    // A registration doesn't imply Windows will run it. Leave enablement to Startup settings.
    internal static List<Startup> ReadStartup() {
        var rows=new List<Startup>();
        foreach(bool common in new[]{false,true}) {
            string scope=common?"All users":"Current user";
            string path=Environment.GetFolderPath(common?Environment.SpecialFolder.CommonStartup:Environment.SpecialFolder.Startup);
            if(Directory.Exists(path))foreach(string file in Directory.EnumerateFiles(path)) {
                if(Path.GetFileName(file).Equals("desktop.ini",StringComparison.OrdinalIgnoreCase))continue;
                rows.Add(new Startup {Name=Path.GetFileName(file),Scope=scope,Source="Startup folder",Location=path});
            }
            var hive=common?Registry.LocalMachine:Registry.CurrentUser;
            foreach(string branch in new[]{@"Software\Microsoft\Windows\CurrentVersion\Run",
                                          @"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Run"}) {
                if(!common && branch.Contains("WOW6432Node"))continue;
                using(var key=hive.OpenSubKey(branch)) {
                    if(key==null)continue;
                    foreach(string name in key.GetValueNames()) {
                        if(String.IsNullOrEmpty(name))continue;
                        rows.Add(new Startup{Name=name,Scope=scope,Source=branch.Contains("WOW6432Node")?"Run (32-bit)":"Run",Location=key.Name});
                    }
                }
            }
        }
        return rows;
    }
    internal List<Service> services;
    internal List<Startup> startups;
    bool fetchingServices,fetchingStartup;
    DateTime lastServices,lastStartup;
    async void ReadInventory(bool force) {
        if(fixture)return;
        var current=section;
        bool service=current==Section.Services;
        if(service) {
            if(fetchingServices || (!force && services!=null && (paused || DateTime.UtcNow-lastServices<TimeSpan.FromSeconds(10))))return;
            fetchingServices=true;
        } else if(current==Section.Startup) {
            if(fetchingStartup || (!force && startups!=null && (paused || DateTime.UtcNow-lastStartup<TimeSpan.FromSeconds(30))))return;
            fetchingStartup=true;
        } else return;
        int version=pauseVersion;
        try {
            if(service) {
                var entries=await Task.Run(()=>ReadServices());
                if(version!=pauseVersion)return;
                services=entries;lastServices=DateTime.UtcNow;
            } else {
                var entries=await Task.Run(()=>ReadStartup());
                if(version!=pauseVersion)return;
                startups=entries;lastStartup=DateTime.UtcNow;
            }
            if(IsVisible && section==current)render();
        } catch(Exception e) {if(IsVisible && current==section)message.Text=e.Message;}
        finally {if(service)fetchingServices=false;else fetchingStartup=false;}
    }
    void ServicesPage() {
        var grid=new TaskTable<Service>("Windows services",s=>s.Name);
        var details=Text("",13,Soft,0,8);
        var show=Command("Show host process",()=>{
            var host=grid.Selected==null?null:grid.Selected.Host(latest);
            if(host==null)return;
            ownerFilter=null;appsOnly=false;
            Navigate(Section.Processes);
            search.Text=host.Id.ToString();
            for(int i=0;i<processes.Items.Count;i++)if(host.Same(processes.At(i)))processes.SelectedIndex=i;
        });
        show.Margin=new Thickness(10,0,0,0);
        FilterBar("Search service, PID or account",show);
        grid.Column("Service","Display",-1.8);
        grid.Column("Name","Name",-1);
        grid.Column("Status","State",109);
        grid.Column("PID","Pid",77,true,"Id");
        grid.Column("Startup","Mode",97);
        grid.Column("Log on as","User",-1);
        grid.SizeChanged+=delegate {grid.Columns[5].Visibility=grid.ActualWidth<730?Visibility.Collapsed:Visibility.Visible;};
        grid.Sort(grid.Columns[0],false);
        Attach(content,details,Dock.Bottom);
        ShowTable(grid);
        Action inspect=()=>{
            var s=grid.Selected;
            var host=s==null?null:s.Host(latest);
            show.IsEnabled=host!=null;
            if(host==null)details.Text=s==null?"Select a service to inspect its host. Service list refreshes every 10 seconds.":
                s.Display+"    \u00b7    "+s.State+"    \u00b7    No verified host";
            else {
                var hosted=services.Where(item=>item.Id==s.Id).ToList();
                details.Text=host.Name+"    \u00b7    "+hosted.Count+" service"+(hosted.Count==1?"":"s")+
                    "    \u00b7    Host CPU  "+host.Load+"    \u00b7    Memory  "+host.Memory+"    \u00b7    I/O  "+host.Rate;
                details.ToolTip=String.Join(", ",hosted.Select(item=>item.Name));
            }
            if(host==null)details.ToolTip=details.Text;
        };
        grid.SelectionChanged+=delegate {inspect();};
        render=()=>{
            var q=search.Text.Trim();
            if(services!=null)grid.Sync(services.Where(s=>Matches(s.Name,q) || Matches(s.Display,q) ||
                Matches(s.User,q) || Matches(s.State,q) || s.Pid==q));
            count.Text=services==null?"Loading\u2026":grid.Items.Count.ToString();
            inspect();
        };
    }
    void StartupPage() {
        var manage=Command("Startup settings",()=>Open("ms-settings:startupapps"),"\uE8A7");
        manage.Margin=new Thickness(10,0,0,0);
        FilterBar("Search startup registrations",manage);
        var note=Text("Run keys and Startup folders only. Check Startup settings for enabled status.",13,Soft,0,8);
        note.TextWrapping=TextWrapping.Wrap;
        Attach(content,note,Dock.Bottom);
        var grid=new TaskTable<Startup>("Startup registrations",s=>s.Location+"\0"+s.Name);
        grid.Column("Name","Name",-1.3);
        grid.Column("Scope","Scope",125);
        grid.Column("Source","Source",139);
        grid.Column("Location","Location",-2);
        grid.Sort(grid.Columns[0],false);
        ShowTable(grid);
        render=()=>{
            var q=search.Text.Trim();
            if(startups!=null)grid.Sync(startups.Where(s=>Matches(s.Name,q) || Matches(s.Scope,q) ||
                Matches(s.Source,q) || Matches(s.Location,q)));
            count.Text=startups==null?"Loading\u2026":grid.Items.Count.ToString();
        };
    }
    void UserPage() {
        var grid=new TaskTable<Account>("Process owners",a=>a.Name);
        Action drill=()=>{
            if(grid.Selected==null)return;
            ownerFilter=grid.Selected.Name;appsOnly=false;
            queries[(int)Section.Processes]="";
            Navigate(Section.Processes);
        };
        var show=Command("Show processes",drill);
        show.Margin=new Thickness(10,0,0,0);show.IsEnabled=false;
        FilterBar("Search process owners",show);
        grid.Column("User","Name",-1);
        grid.Column("Processes","Processes",113,true);
        grid.Column("CPU","Load",94,true,"Cpu");
        grid.Column("Memory","Resident",135,true,"Memory");
        grid.Column("I/O","Rate",127,true,"IO");
        grid.Sort(grid.Columns[3],true);
        grid.SelectionChanged+=delegate {show.IsEnabled=grid.Selected!=null;};
        var note=Text("Includes service accounts. Unavailable owners are grouped under \u2014. Shared pages count in each working set.",13,Soft,0,8);
        note.TextWrapping=TextWrapping.Wrap;
        Attach(content,note,Dock.Bottom);
        ShowTable(grid,drill);
        render=()=>{
            if(latest==null)return;
            var q=search.Text.Trim();
            grid.Sync(latest.Rows.Where(p=>Matches(p.User,q)).GroupBy(p=>p.User).Select(group=>new Account {
                Name=group.Key,Processes=group.Count(),Memory=group.Sum(p=>p.Bytes),
                Cpu=group.Any(p=>p.Cpu>=0)?group.Sum(p=>Math.Max(0,p.Cpu)):-1,
                IO=group.Any(p=>p.IO>=0)?group.Sum(p=>Math.Max(0,p.IO)):-1
            }));
            count.Text=grid.Items.Count.ToString();
        };
    }
}
}
