using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Text;
using System.Threading.Tasks;
using System.Web.Script.Serialization;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;
using Json = System.Collections.Generic.Dictionary<string,object>;

namespace Glaze {
sealed class Settings : EditableWindow {
    [STAThread] static int Main() { return Launch(() => new Settings(false)); }
    internal Settings(bool testing) : base("Glaze Settings",820,754,testing) {}
    readonly List<Tuple<FrameworkElement,string>> rows = new List<Tuple<FrameworkElement,string>>();
    TextBlock group;
    string lastQuery="";
    void Group(StackPanel list,string label) {
        group=Text(label,16,Ink,0,10,true);
        list.Children.Add(group);
    }
    void Add(StackPanel list, FrameworkElement content, string label) {
        rows.Add(Tuple.Create(content,label+" "+group.Text));
        content.Tag=group;
        list.Children.Add(content);
    }
    void Filter(string q) {
        foreach (var pair in rows)
            pair.Item1.Visibility = pair.Item2.IndexOf(q,StringComparison.CurrentCultureIgnoreCase)>=0 ?
                Visibility.Visible : Visibility.Collapsed;
        foreach(var set in rows.GroupBy(p=>(TextBlock)p.Item1.Tag))
            set.Key.Visibility=set.Any(p=>p.Item1.Visibility==Visibility.Visible)?Visibility.Visible:Visibility.Collapsed;
        if(!rows.Any(p=>p.Item1.Visibility==Visibility.Visible)) message.Text="No matching settings";
        else if(message.Text=="No matching settings") message.Text="";
    }
    void Preference(StackPanel list, Json config, string title, string path, string[] labels, object[] options) {
        var row = new DockPanel();
        object value = Get(config,path);
        if(value==null && path=="/engine/during_games")value="pause";
        if(value==null && path.StartsWith("/experimental/"))value=false;
        var controls = Row();
        for (int i=0; i<labels.Length; i++) {
            var selected = options[i];
            string label = labels[i];
            var b = Button(label, () => Apply(title + "  /  " + label, Set(path, selected)));
            bool active = Object.Equals(value, selected);
            b.Background = active ? Chosen : Brushes.Transparent;
            b.Foreground = active ? (Contrast ? SystemColors.HighlightTextBrush : AccentInk) : Soft;
            System.Windows.Automation.AutomationProperties.SetName(b, title + " " + label + (active ? " selected" : ""));
            controls.Children.Add(b);
        }
        Attach(row, controls, Dock.Right);
        row.Children.Add(Text(title,14,Ink,2));
        Add(list,Panel(row,9),title+" "+String.Join(" ",labels));
    }
    protected override async void LayoutContent() {
        var header = new DockPanel();
        if (lastChange != null) Attach(header, Button("Undo last edit", () => Apply("Undo"), "\uE7A7"), Dock.Right);
        Attach(header, Button("Refresh", Rebuild, "\uE72C"), Dock.Right);
        header.Children.Add(Text("Settings",27,Ink,0,0,true));
        Attach(page,header,Dock.Top);
        header.Margin=new Thickness(0,0,0,16);
        rows.Clear();
        var query=Search("Find a setting",q=>{lastQuery=q;Filter(q);});
        query.Text=lastQuery;
        query.CaretIndex=query.Text.Length;
        var list = new StackPanel();
        page.Children.Add(Scroller(list));
        var current = generation;
        try {
            Json report = fixture ? Control("inspect config --effective") :
                await Task.Run(() => Control("inspect config --effective"));
            if (current != generation) return;
            var config = Get(report,"documents/config/effective") as Json;
            if (config == null) throw new InvalidDataException("Unable to read settings. Open Studio for diagnostics.");
            var tri = new object[]{ null, true, false };
            var yn = new string[]{ "Default","On","Off" };
            Group(list,"Windows");
            Preference(list,config,"Power mode","/system/power_mode",new[]{"Default","Efficient","Balanced","Performance"},
                new object[]{null,"efficiency","balanced","performance"});
            Preference(list,config,"Game Mode","/system/game_mode",yn,tri);
            Preference(list,config,"File extensions","/system/show_extensions",yn,tri);
            Preference(list,config,"Hidden files","/system/show_hidden",yn,tri);
            Preference(list,config,"Separate Explorer process","/system/separate_process",yn,tri);
            Group(list,"Files and search");
            Preference(list,config,"Open folders in Glaze Files","/experimental/files_default",new[]{"On","Off"},new object[]{true,false});
            Preference(list,config,"Index filenames in Glaze","/experimental/file_index",new[]{"On","Off"},new object[]{true,false});
            Group(list,"Wallpaper");
            Preference(list,config,"Frame limit","/engine/fps",new[]{"Default","24","30","60","120"},
                new object[]{ null,24,30,60,120 });
            Preference(list,config,"After 1 minute idle","/engine/idle_fps",new[]{"No extra limit","12 FPS","24 FPS","30 FPS"},new object[]{null,12,24,30});
            Preference(list,config,"During games","/engine/during_games",new[]{"Pause","Keep playing"},new object[]{"pause","keep"});
            Preference(list,config,"Glaze wallpaper","/wallpaper_enabled",new[]{"On","Off"},new object[]{true,false});
            Preference(list,config,"Keep a still on Windows","/static_snapshot",new[]{"On","Off"},new object[]{true,false});
            Preference(list,config,"Pause on battery","/pause_on_battery",new[]{"On","Off"},new object[]{true,false});
            Preference(list,config,"Pause in fullscreen","/pause_on_fullscreen",new[]{"On","Off"},new object[]{true,false});
            Group(list,"Open in another app");
            var more = new WrapPanel();
            more.Children.Add(Button("Glaze Studio", () => RunFile("glaze-studio.exe")));
            more.Children.Add(Button("Displays", () => Open("ms-settings:display")));
            more.Children.Add(Button("Sound", () => Open("ms-settings:sound")));
            more.Children.Add(Button("Windows Settings", () => Open("ms-settings:")));
            Add(list,more,"Glaze Studio sound Windows settings displays");
            Filter(search.Text.Trim());
        } catch (Exception e) { message.Text = e.Message; if (fixture) throw; }
    }
}
}
