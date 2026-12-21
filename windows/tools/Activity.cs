using System;
using System.Diagnostics;
using System.Collections.Generic;
using System.Linq;
using System.Runtime.InteropServices;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;

namespace Glaze {
sealed class TaskManager : GlazeWindow {
    [STAThread] static int Main() { return Launch(() => new TaskManager(false)); }
    internal TaskManager(bool testing) : base("Glaze Task Manager",916,694,testing,20) {}
    [DllImport("user32.dll")] static extern bool SetForegroundWindow(IntPtr window);
    [DllImport("user32.dll")] static extern bool ShowWindowAsync(IntPtr window, int command);
    [DllImport("user32.dll")] static extern bool IsIconic(IntPtr window);

    // A retained PID alone isn't authority to act on a newly started process.
    void WindowAction(Sample s, bool close) {
        if (s == null || s.Born <= 0) { message.Text = "Select a running application."; return; }
        using (var p = Process.GetProcessById(s.Id)) {
            if (p.StartTime.ToUniversalTime().Ticks != s.Born || p.HasExited) {
                message.Text = "That application has exited."; return;
            }
            var hwnd = p.MainWindowHandle;
            if (hwnd == IntPtr.Zero) { message.Text = "This process has no main window."; return; }
            if (!close) {
                if (IsIconic(hwnd)) ShowWindowAsync(hwnd,9);
                if (!SetForegroundWindow(hwnd)) message.Text = "Windows could not activate this window.";
                return;
            }
            if (s.Glaze) { message.Text = "Use Quit in the Glaze tray menu to restore the desktop."; return; }
            if (MessageBox.Show(this, "Ask " + s.Name + " to close its window?", "Close application",
                    MessageBoxButton.OKCancel,MessageBoxImage.Question,MessageBoxResult.Cancel) != MessageBoxResult.OK) return;
            if (!p.HasExited && p.StartTime.ToUniversalTime().Ticks == s.Born && p.MainWindowHandle == hwnd)
                message.Text = p.CloseMainWindow() ? "Close requested." : "Windows declined the request.";
        }
    }


    // Recheck the selected process after the dialog. Never use a stale PID as the target.
    static void SelectedApp(Sample s,bool end) {
        if(s==null || s.Born==0)return;
        using(var p=Process.GetProcessById(s.Id)) {
            if(p.StartTime.ToUniversalTime().Ticks!=s.Born || p.HasExited)
                throw new InvalidOperationException("This process has exited.");
            string exe=p.MainModule.FileName;
            if(!end) {
                var folder=System.IO.Path.GetDirectoryName(exe);
                RunFile("glaze-files.exe","\""+folder.TrimEnd('\\')+"\\.\"");
                return;
            }
            // Retain the handle throughout confirmation, including the final identity check.
            if(p.Handle==IntPtr.Zero)return;
            var window=p.MainWindowHandle;
            if(window==IntPtr.Zero || s.Glaze ||
                exe.StartsWith(Environment.GetFolderPath(Environment.SpecialFolder.Windows)+"\\",StringComparison.OrdinalIgnoreCase))
                throw new InvalidOperationException("Choose a desktop app with a window. For system processes, use Windows Task Manager.");
            using(var me=Process.GetCurrentProcess())
                if(p.SessionId!=me.SessionId)throw new InvalidOperationException("This app belongs to another session.");
            if(MessageBox.Show("End "+s.Name+" (PID "+s.Id+") immediately?\n\nUnsaved work in this app will be lost.",
                "End task",MessageBoxButton.YesNo,MessageBoxImage.Warning,MessageBoxResult.No)!=MessageBoxResult.Yes)return;
            p.Refresh();
            if(!p.HasExited && p.StartTime.ToUniversalTime().Ticks==s.Born && p.MainWindowHandle==window)p.Kill();
        }
    }

    protected override void LayoutContent() {
        var mast = new DockPanel { Margin=new Thickness(0,0,0,16) };
        Attach(mast,Button("Performance",() => RunFile("glaze-performance.exe"),"\uE9D9"),Dock.Right);
        var title=Text("Processes",25,Ink,0,0,true);
        mast.Children.Add(title);
        Attach(page,mast,Dock.Top);
        string filter = "";
        string order = "Memory";
        bool descending = true;
        var list = new ListBox { Background = Base, Foreground = Ink, BorderThickness = new Thickness(0),
            HorizontalContentAlignment = HorizontalAlignment.Stretch, SelectionMode = SelectionMode.Single };
        ScrollViewer.SetHorizontalScrollBarVisibility(list,ScrollBarVisibility.Disabled);
        list.Resources[SystemColors.HighlightBrushKey] = Chosen;
        list.Resources[SystemColors.HighlightTextBrushKey] = Ink;
        list.Resources[SystemColors.InactiveSelectionHighlightBrushKey] = Chosen;
        list.Resources[SystemColors.InactiveSelectionHighlightTextBrushKey] = Ink;
        if (!Contrast) list.ItemContainerStyle = (Style)System.Windows.Markup.XamlReader.Parse(
            @"<Style xmlns='http://schemas.microsoft.com/winfx/2006/xaml/presentation' TargetType='ListBoxItem'>
              <Setter Property='Template'><Setter.Value><ControlTemplate TargetType='ListBoxItem'>
              <Border Background='{TemplateBinding Background}' CornerRadius='6' Padding='10,7'><ContentPresenter/></Border>
              </ControlTemplate></Setter.Value></Setter>
              <Style.Triggers>
                <Trigger Property='IsMouseOver' Value='True'><Setter Property='Background' Value='#23252B'/></Trigger>
                <Trigger Property='IsSelected' Value='True'><Setter Property='Background' Value='#313A4B'/></Trigger>
              </Style.Triggers></Style>");
        list.ItemTemplate = (DataTemplate)System.Windows.Markup.XamlReader.Parse(
            @"<DataTemplate xmlns='http://schemas.microsoft.com/winfx/2006/xaml/presentation'>
              <Grid><Grid.ColumnDefinitions><ColumnDefinition/><ColumnDefinition Width='85'/><ColumnDefinition Width='105'/><ColumnDefinition Width='125'/><ColumnDefinition Width='125'/></Grid.ColumnDefinitions>
              <TextBlock Text='{Binding Title}' ToolTip='{Binding Title}' TextTrimming='CharacterEllipsis'/>
              <TextBlock Grid.Column='1' Text='{Binding Number}' HorizontalAlignment='Right'/>
              <TextBlock Grid.Column='2' Text='{Binding Load}' HorizontalAlignment='Right'/>
              <TextBlock Grid.Column='3' Text='{Binding Memory}' HorizontalAlignment='Right'/>
              <TextBlock Grid.Column='4' Text='{Binding Private}' HorizontalAlignment='Right'/>
              </Grid></DataTemplate>");
        list.SelectedValuePath = "Data";
        Snapshot latest = null;
        Sample selected = null;
        bool replacing = false;
        list.SelectionChanged += delegate { if (!replacing) selected = list.SelectedValue as Sample; };
        list.MouseDoubleClick += delegate { Guard(() => WindowAction(selected,false)); };
        Action render = () => {
            if (latest == null) return;
            var rows = latest.Rows.Where(s => (s.Name.IndexOf(filter,StringComparison.OrdinalIgnoreCase) >= 0 ||
                s.Id.ToString() == filter));
            int sign = descending ? -1 : 1;
            var ordered = order == "Process" ?
                (descending ? rows.OrderByDescending(s=>s.Name) : rows.OrderBy(s=>s.Name)) :
                rows.OrderBy(s => sign * (order == "CPU" ? s.Cpu : order == "PID" ? s.Id : order=="Private" ? s.PrivateBytes : s.MiB));
            var display = ordered.ThenBy(s => s.Id).Select(s => new {
                Data=s,Title=s.Name,Number=s.Id.ToString(),Load=Snapshot.Percent(s.Cpu),Private=(s.PrivateBytes/1048576.0).ToString("N1")+" MiB",Memory=s.MiB.ToString("N1") + " MiB"
            }).ToList();
            replacing = true;
            list.ItemsSource = display;
            list.SelectedItem = display.FirstOrDefault(a => a.Data.Same(selected));
            selected = list.SelectedValue as Sample;
            replacing = false;
        };
        Search("Filter by process or PID", q => {filter = q; render();});
        var footer = new WrapPanel(); footer.Margin = new Thickness(0,12,0,0);
        var activate=Button("Switch to",()=>WindowAction(selected,false));
        var close=Button("Request close",()=>WindowAction(selected,true));
        var reveal=Button("File location",()=>SelectedApp(selected,false));
        var end=Button("End task",()=>SelectedApp(selected,true));
        end.Foreground=Danger;
        activate.IsEnabled=close.IsEnabled=reveal.IsEnabled=end.IsEnabled=false;
        list.SelectionChanged+=delegate {
            var chosen=list.SelectedValue as Sample;
            activate.IsEnabled=chosen!=null && chosen.Born>0;
            reveal.IsEnabled=activate.IsEnabled;
            close.IsEnabled=end.IsEnabled=activate.IsEnabled && !chosen.Glaze;
        };
        footer.Children.Add(activate);
        footer.Children.Add(reveal);
        footer.Children.Add(close);
        footer.Children.Add(end);
        var pause = Button("Pause updates",delegate {});
        pause.Click += delegate {
            if (pulse.IsEnabled) { pulse.Stop(); pause.Content = "Resume updates"; }
            else { latest = null; pulse.Start(); refresh(); pause.Content = "Pause updates"; }
        };
        footer.Children.Add(pause);
        footer.Children.Add(Button("Windows Task Manager",() => Open(System.IO.Path.Combine(Environment.SystemDirectory,"taskmgr.exe"))));
        Attach(page,footer,Dock.Bottom);
        var columns = new DockPanel { Margin = new Thickness(0,0,0,5) };
        var headers=new Dictionary<string,Button>();
        Action indicate=()=>{
            foreach(var header in headers) {
                bool active=header.Key==order;
                header.Value.Foreground=active?Accent:Soft;
                header.Value.Content=header.Key+(active?(descending?"  ↓":"  ↑"):"");
            }
        };
        foreach (var name in new[]{"Private","Memory","CPU","PID","Process"}) {
            var button = Button(name,() => {
                descending = order == name ? !descending : name != "Process"; order = name; indicate(); render();
            });
            button.Background = Brushes.Transparent;
            headers.Add(name,button);
            if(name=="Private") button.ToolTip="Private commit. Includes memory that can be paged out.";
            if(name=="Memory") button.ToolTip="Working set. Includes shared resident pages.";
            if (name != "Process") {
                button.Width = (name == "Memory" || name=="Private") ? 118 : name == "CPU" ? 98 : 78;
                button.HorizontalContentAlignment = HorizontalAlignment.Right;
                Attach(columns,button,Dock.Right);
            } else {
                button.HorizontalContentAlignment = HorizontalAlignment.Left;
                columns.Children.Add(button);
            }
        }
        indicate();
        Attach(page,columns,Dock.Top);
        page.Children.Add(list);
        int current = generation;
        bool pending = false;
        refresh = async () => {
            if (pending) return;
            pending = true;
            try {
                var next = fixture ? Snapshot.Fixture() : await Task.Run(() => Snapshot.Read(latest));
                if (generation != current || (!fixture && !pulse.IsEnabled)) return;
                latest = next;
                message.Text = latest.Rows.Count+" processes      /      "+Snapshot.Percent(latest.Cpu)+" system CPU      /      Memory includes shared pages";
                render();
            } catch (Exception ex) { message.Text = ex.Message; }
            finally { pending = false; }
        };
        if (!fixture) pulse.Start(); refresh();
    }
}
}
