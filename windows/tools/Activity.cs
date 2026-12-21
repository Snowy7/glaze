using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;

namespace Glaze {
sealed partial class TaskManager : EditableWindow {
    [STAThread] static int Main(string[] args) {
        return Launch(()=>new TaskManager(false,args.Contains("--performance")));
    }

    internal enum Section { Processes, Performance, Details, Users, Services, Startup, Glaze }
    static readonly string[] Titles={"Processes","Performance","Details","Users","Services","Startup apps","Glaze"};
    static readonly string[] Icons={"\uE8FD","\uE9D9","\uE8A5","\uE716","\uE713","\uE7B5","\uE790"};
    internal TaskManager(bool testing,bool performance=false) : base("Glaze Task Manager",1140,778,testing) {
        section=performance?Section.Performance:Section.Processes;
        body.Margin=new Thickness(0);
        body.Children.Remove(message);
        message.Margin=new Thickness(0,9,0,0);
        message.SetBinding(ToolTipProperty,new System.Windows.Data.Binding("Text"){Source=message});
        var hide=new DataTrigger {Binding=new System.Windows.Data.Binding("Text"){Source=message},Value=""};
        hide.Setters.Add(new Setter(VisibilityProperty,Visibility.Collapsed));
        var messageStyle=new Style(typeof(TextBlock));
        messageStyle.Triggers.Add(hide);
        message.Style=messageStyle;
        Closed+=delegate {if(!sampling)disk.Dispose();};
    }
    Section section;
    readonly DiskCounters disk=new DiskCounters();
    readonly Button[] nav=new Button[Titles.Length];
    readonly string[] queries=new string[Titles.Length];
    readonly DockPanel main=new DockPanel {Margin=new Thickness(22,19,22,16)};
    readonly TextBlock count=Text("",13,Soft,12);
    readonly TextBlock heading=Text("",26,Ink,0,0,true);
    readonly TextBlock status=Text("",13,Soft,10);
    readonly DockPanel content=new DockPanel();
    internal TaskTable<Sample> processes;
    internal Snapshot latest;
    Action render;
    Action enter;
    DataGrid table;
    Button pause;
    bool paused,sampling,compact;
    int pauseVersion;

    [DllImport("user32.dll")] static extern bool SetForegroundWindow(IntPtr window);
    [DllImport("user32.dll")] static extern bool ShowWindowAsync(IntPtr window, int command);
    [DllImport("user32.dll")] static extern bool IsIconic(IntPtr window);

    // A retained PID alone isn't authority to act on a newly started process.
    void WindowAction(Sample s, bool close) {
        if(fixture)return;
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
            p.Refresh();
            if (!p.HasExited && p.StartTime.ToUniversalTime().Ticks == s.Born && p.MainWindowHandle == hwnd)
                message.Text = p.CloseMainWindow() ? "Close requested." : "Windows declined the request.";
        }
    }


    // Recheck the selected process after the dialog. Never use a stale PID as the target.
    void SelectedApp(Sample s,bool end) {
        if(fixture || s==null || s.Born==0)return;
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
            if(MessageBox.Show(this,"End "+s.Name+" (PID "+s.Id+") immediately?\n\nUnsaved work in this app will be lost.",
                "End task",MessageBoxButton.YesNo,MessageBoxImage.Warning,MessageBoxResult.No)!=MessageBoxResult.Yes)return;
            p.Refresh();
            if(!p.HasExited && p.StartTime.ToUniversalTime().Ticks==s.Born && p.MainWindowHandle==window)p.Kill();
        }
    }

    Button Command(string label,Action action,string glyph=null) {
        var button=Button(label,action,glyph);
        button.Padding=new Thickness(11,6,11,6);
        button.FontSize=13;
        button.Background=Card;
        return button;
    }
    Button IconButton(string name,string glyph,Action action) {
        var b=Command(name,action);
        b.Content=Symbol(glyph,16,null);
        b.ToolTip=name;
        b.Width=36;
        b.Padding=new Thickness(0);
        return b;
    }
    void Status() {
        int interval=section==Section.Services?10:section==Section.Startup?30:2;
        status.Text=paused?"Paused":"Live  \u00b7  "+interval+" s";
        status.Foreground=paused?Warning:Success;
        var label=paused?"Resume updates (Ctrl+P)":"Pause updates (Ctrl+P)";
        pause.ToolTip=label;
        pause.Content=Symbol(paused?"\uE768":"\uE769",16,null);
        AutomationProperties.SetName(pause,label);
    }
    internal void PauseUpdates() {
        paused=!paused;
        pauseVersion++;
        Status();
        if(paused)pulse.Stop();
        else if(!fixture){pulse.Start();RefreshNow();}
    }
    void RefreshNow() {
        if(fixture)return;
        SampleNow();
        ReadInventory(true);
    }
    async void SampleNow() {
        if(sampling || fixture)return;
        int version=pauseVersion;
        var previous=latest;
        sampling=true;
        try {
            var next=await Task.Run(()=>{
                var sample=Snapshot.Read(previous);
                disk.Update(sample);
                return sample;
            });
            if(IsVisible && pauseVersion==version)Publish(next);
        } catch(Exception e) {message.Text=e.Message;}
        finally {
            sampling=false;
            if(!IsVisible)disk.Dispose();
            else if(version!=pauseVersion && !paused)SampleNow();
        }
    }
    internal void Publish(Snapshot next) {
        foreach(var row in next.Rows)row.MemoryShare=next.Physical>0?100.0*row.Bytes/next.Physical:0;
        latest=next;
        History(next);
        if(render!=null)render();
    }

    protected override void LayoutContent() {
        if(heading.Parent!=null)((DockPanel)heading.Parent).Children.Clear();
        main.Children.Clear();
        var sidebar=new DockPanel {Background=Rail};
        var rail=new DockPanel {Margin=new Thickness(10,21,10,14)};
        sidebar.Children.Add(rail);
        var brand=Row();
        brand.Margin=new Thickness(12,5,0,27);
        brand.Children.Add(Symbol("\uE9D9",21,AccentInk));
        var name=Text("Task Manager",16,Ink,12,0,true);
        brand.Children.Add(name);
        Attach(rail,brand,Dock.Top);
        var system=Command("Windows Task Manager",()=>Open(Path.Combine(Environment.SystemDirectory,"taskmgr.exe")));
        system.ToolTip="Open Windows Task Manager";
        system.Margin=new Thickness(0);
        system.Background=Brushes.Transparent;
        system.HorizontalContentAlignment=HorizontalAlignment.Left;
        Attach(rail,system,Dock.Bottom);
        var menu=new StackPanel();
        rail.Children.Add(menu);
        for(int i=0;i<nav.Length;i++) {
            var destination=(Section)i;
            var item=Command(Titles[i],()=>Navigate(destination));
            item.Height=40;
            item.Margin=new Thickness(0,0,0,4);
            item.ToolTip=Titles[i]+"  (Ctrl+"+(i+1)+")";
            item.HorizontalContentAlignment=HorizontalAlignment.Left;
            item.Padding=new Thickness(12,0,0,0);
            item.FontSize=14;
            if(destination==Section.Glaze) {
                menu.Children.Add(new Border {Height=1,Background=Line,Margin=new Thickness(10,10,10,14)});
            }
            menu.Children.Add(item);
            nav[i]=item;
        }
        Action resize=()=>{
            compact=ActualWidth<992;
            sidebar.Width=compact?66:192;
            name.Visibility=compact?Visibility.Collapsed:Visibility.Visible;
            main.Margin=compact?new Thickness(14,16,14,12):new Thickness(22,19,22,16);
            var shortcut=Row();
            shortcut.Children.Add(Symbol("\uE8A7",16,null));
            if(!compact)shortcut.Children.Add(Text("Windows Task Manager",12,Soft,6));
            system.Content=shortcut;
            MarkNavigation();
        };
        resize();
        arrange=resize;
        SizeChanged-=PageResized;
        SizeChanged+=PageResized;
        Attach(page,sidebar,Dock.Left);
        page.Children.Add(main);
        var top=new DockPanel {Margin=new Thickness(0,0,0,18)};
        var run=Primary("Run new task",RunTask,"\uE710");
        run.Margin=new Thickness(0);
        run.FontSize=13;
        run.ToolTip="Run new task (Ctrl+N)";
        if(Contrast)run.Background=SystemColors.HighlightBrush;
        Attach(top,run,Dock.Right);
        pause=IconButton("Pause updates","\uE769",PauseUpdates);
        Attach(top,IconButton("Refresh (F5)","\uE72C",RefreshNow),Dock.Right);
        Attach(top,pause,Dock.Right);
        Attach(top,status,Dock.Right);
        Attach(top,heading,Dock.Left);
        top.Children.Add(count);
        Attach(main,top,Dock.Top);
        Attach(main,message,Dock.Bottom);
        main.Children.Add(content);
        Navigate(section);
        pageKey=Keys;
        refresh=()=>{SampleNow();ReadInventory(false);};
        if(!fixture && !paused){pulse.Start();SampleNow();}
    }
    Action arrange;
    void PageResized(object sender,SizeChangedEventArgs e) {
        if((ActualWidth<992)!=compact)arrange();
    }
    void MarkNavigation() {
        for(int i=0;i<nav.Length;i++) {
            var active=(int)section==i;
            var label=Row();
            label.Children.Add(Symbol(Icons[i],17,null));
            var foreground=active?(Contrast?SystemColors.HighlightTextBrush:AccentInk):Ink;
            if(!compact)label.Children.Add(Text(Titles[i],14,foreground,13,0,active));
            nav[i].Background=active?Chosen:Brushes.Transparent;
            nav[i].Foreground=foreground;
            nav[i].Content=label;
            AutomationProperties.SetName(nav[i],Titles[i]+(active?" selected":""));
        }
    }
    internal void Navigate(Section next) {
        section=next;
        Status();
        MarkNavigation();
        heading.Text=Titles[(int)next];
        message.Text=count.Text="";
        content.Children.Clear();
        search=null;render=null;enter=null;table=null;processes=null;
        switch(section) {
            case Section.Processes: ProcessPage();break;
            case Section.Performance: PerformancePage();break;
            case Section.Details: ProcessPage(true);break;
            case Section.Users: UserPage();break;
            case Section.Services: ServicesPage();break;
            case Section.Startup: StartupPage();break;
            case Section.Glaze: GlazePage();break;
        }
        if(render!=null)render();
        ReadInventory(false);
    }
    void Keys(KeyEventArgs e) {
        var control=Keyboard.Modifiers==ModifierKeys.Control;
        if(control && ((e.Key>=Key.D1 && e.Key<=Key.D7) || e.Key==Key.Tab)) {
            var target=e.Key==Key.Tab?(Section)(((int)section+1)%nav.Length):(Section)(e.Key-Key.D1);
            Navigate(target);
            nav[(int)target].Focus();
        } else if(control && e.Key==Key.N)Guard(RunTask);
        else if(control && e.Key==Key.P)PauseUpdates();
        else if(e.Key==Key.F5)RefreshNow();
        else if(e.SystemKey==Key.F && Keyboard.Modifiers==ModifierKeys.Alt && search!=null) {
            search.Focus();search.SelectAll();
        } else if(e.Key==Key.Down && search!=null && search.IsKeyboardFocused && table.Items.Count>0) {
            if(table.SelectedIndex<0)table.SelectedIndex=0;
            table.CurrentCell=new DataGridCellInfo(table.SelectedItem,table.Columns[0]);
            table.ScrollIntoView(table.SelectedItem);
            table.Focus();
        } else if(e.Key==Key.Enter && enter!=null && table.IsKeyboardFocusWithin &&
                  table.SelectedItem!=null && !(Keyboard.FocusedElement is System.Windows.Controls.Primitives.DataGridColumnHeader))Guard(enter);
        else return;
        e.Handled=true;
    }

    // Keep the program and arguments separate. No shell expansion or elevation.
    void RunTask() {
        if(fixture)return;
        if(TaskDialog().ShowDialog()==true)RefreshNow();
    }
    internal Window TaskDialog() {
        var dialog=new Window {Owner=this,Title="Run new task",Width=490,SizeToContent=SizeToContent.Height,
            WindowStartupLocation=WindowStartupLocation.CenterOwner,Background=Base,Foreground=Ink,FontSize=14,
            ResizeMode=ResizeMode.NoResize,ShowInTaskbar=false};
        dialog.SetResourceReference(FontFamilyProperty,"Glaze.Font");
        dialog.SourceInitialized+=delegate {StyleFrame(dialog);};
        var form=new StackPanel {Margin=new Thickness(22)};
        dialog.Content=form;
        var path=Input("Program");
        var args=Input("Arguments");
        form.Children.Add(Text("Program",14,Ink,0,6,true));
        var line=new DockPanel();
        var browse=Command("Browse",()=>{
            if(fixture)return;
            var file=new Microsoft.Win32.OpenFileDialog {Filter="Applications (*.exe)|*.exe"};
            if(file.ShowDialog(dialog)==true)path.Text=file.FileName;
        });
        browse.Margin=new Thickness(8,0,0,0);
        Attach(line,browse,Dock.Right);
        line.Children.Add(path);
        form.Children.Add(line);
        form.Children.Add(Text("Arguments (optional)",14,Ink,0,9));
        form.Children.Add(args);
        var feedback=Text("",13,Danger,0,8);feedback.TextWrapping=TextWrapping.Wrap;
        form.Children.Add(feedback);
        var actions=Row();actions.HorizontalAlignment=HorizontalAlignment.Right;
        var run=Primary("Run",()=>{
            if(fixture)return;
            try {
                string exe=path.Text.Trim().Trim('"');
                if(String.IsNullOrWhiteSpace(exe))return;
                using(Process.Start(new ProcessStartInfo(exe,args.Text) {UseShellExecute=false})){}
                dialog.DialogResult=true;
            } catch(Exception ex) {feedback.Text=ex.Message;}
        });
        run.IsDefault=true;
        if(Contrast)run.Background=SystemColors.HighlightBrush;
        run.IsEnabled=false;
        path.TextChanged+=delegate {run.IsEnabled=!String.IsNullOrWhiteSpace(path.Text);};
        var cancel=Command("Cancel",()=>dialog.Close());
        cancel.Margin=new Thickness(0);cancel.IsCancel=true;
        actions.Children.Add(run);actions.Children.Add(cancel);
        form.Children.Add(actions);
        dialog.Loaded+=delegate {path.Focus();};
        return dialog;
    }
    static TextBox Input(string name) {
        var input=new TextBox {Background=Card,Foreground=Ink,CaretBrush=Ink,BorderBrush=Line,BorderThickness=new Thickness(1),
            Padding=new Thickness(8,6,8,6),VerticalContentAlignment=VerticalAlignment.Center};
        AutomationProperties.SetName(input,name);
        input.GotKeyboardFocus+=delegate {input.BorderBrush=Accent;};
        input.LostKeyboardFocus+=delegate {input.BorderBrush=Line;};
        return input;
    }

    void FilterBar(string hint,UIElement tools=null) {
        var line=new DockPanel {Margin=new Thickness(0,0,0,13)};
        if(tools!=null)Attach(line,tools,Dock.Right);
        var input=search=Input(hint);
        input.BorderThickness=new Thickness(0);input.Background=Brushes.Transparent;
        input.Padding=new Thickness(0);input.FontSize=14;
        var frame=new Border {BorderBrush=Line,BorderThickness=new Thickness(1),
            Background=Card,Padding=new Thickness(11,0,4,0),Height=36};
        frame.SetResourceReference(Border.CornerRadiusProperty,"Glaze.ControlRadius");
        var row=new DockPanel();frame.Child=row;
        Attach(row,Symbol("\uE721",15,Soft),Dock.Left);
        var clear=IconButton("Clear search (Esc)","\uE711",()=>{input.Clear();input.Focus();});
        clear.MinHeight=26;clear.Height=26;clear.Width=26;clear.Margin=new Thickness(0);
        Attach(row,clear,Dock.Right);
        var overlay=new Grid {Margin=new Thickness(10,0,0,0)};
        var placeholder=Text(hint,13,Soft);
        placeholder.IsHitTestVisible=false;
        overlay.Children.Add(placeholder);
        overlay.Children.Add(input);
        row.Children.Add(overlay);
        input.GotKeyboardFocus+=delegate {frame.BorderBrush=Accent;};
        input.LostKeyboardFocus+=delegate {frame.BorderBrush=Line;};
        int index=(int)section;
        Action showHint=()=>{
            clear.Visibility=input.Text.Length==0?Visibility.Collapsed:Visibility.Visible;
            placeholder.Visibility=input.Text.Length==0?Visibility.Visible:Visibility.Collapsed;
        };
        input.Text=queries[index]??"";
        showHint();
        input.TextChanged+=delegate {
            queries[index]=input.Text;showHint();
            if(render!=null)render();
        };
        line.Children.Add(frame);
        Attach(content,line,Dock.Top);
    }
    static bool Matches(string text,string q) {
        return text!=null && text.IndexOf(q,StringComparison.OrdinalIgnoreCase)>=0;
    }
    void ShowTable(DataGrid grid,Action activate=null) {
        table=grid;enter=activate;
        if(activate!=null)grid.MouseDoubleClick+=(s,e)=>{
            var row=ItemsControl.ContainerFromElement(grid,e.OriginalSource as DependencyObject) as DataGridRow;
            if(row!=null && row.Item==grid.SelectedItem)Guard(activate);
        };
        var area=new Grid();
        var empty=Text("No matching items",15,Soft);empty.HorizontalAlignment=HorizontalAlignment.Center;
        grid.ItemContainerGenerator.ItemsChanged+=delegate {
            empty.Visibility=grid.Items.Count==0?Visibility.Visible:Visibility.Collapsed;
        };
        area.Children.Add(grid);
        area.Children.Add(empty);
        content.Children.Add(area);
    }
    static TaskTable<Sample> ProcessTable(bool details=false) {
        var grid=new TaskTable<Sample>("Processes",p=>p.Id+"/"+p.Born);
        grid.Column("Name","Name",-1.8,icon:true);
        grid.Column("PID","Id",74,true);
        if(details) {
            grid.Column("Threads","Threads",88,true);
            grid.Column("Handles","Handles",88,true);
            grid.Column("CPU time","CpuTime",100,true,"CpuTicks","Total processor time in days, hours, minutes and seconds");
            grid.Column("Read I/O","ReadRate",104,true,"Reads");
            grid.Column("Write I/O","WriteRate",104,true,"Writes");
            grid.Column("Started","Started",139,false,"Born");
            grid.Sort(grid.Columns[0],false);
            grid.SizeChanged+=delegate {
                grid.Columns[7].Visibility=grid.ActualWidth<860?Visibility.Collapsed:Visibility.Visible;
                grid.Columns[3].Visibility=grid.ActualWidth<720?Visibility.Collapsed:Visibility.Visible;
                grid.Columns[2].Visibility=grid.ActualWidth<635?Visibility.Collapsed:Visibility.Visible;
            };
            return grid;
        }
        grid.Column("User","User",-1.1);
        grid.Column("CPU","Load",79,true,"Cpu","Share of all logical processors");
        grid.Column("Memory","Memory",114,true,"Bytes","Working set, including shared pages");
        grid.Column("Private","Commit",111,true,"PrivateBytes","Private committed memory, including paged-out data");
        grid.Column("I/O","Rate",113,true,"IO","Read and write traffic, including files, pipes and network");
        grid.Tint(3,"Cpu",Accent);
        grid.Tint(4,"MemoryShare",MemoryInk);
        grid.Sort(grid.Columns[4],true);
        grid.SizeChanged+=delegate {
            grid.Columns[2].Visibility=grid.ActualWidth<690?Visibility.Collapsed:Visibility.Visible;
            grid.Columns[5].Visibility=grid.ActualWidth<790?Visibility.Collapsed:Visibility.Visible;
        };
        return grid;
    }
    bool appsOnly;
    string ownerFilter;
    void ProcessPage(bool detailPage=false) {
        Action summary=delegate {};
        if(!detailPage)summary=ResourceStrip();
        var tools=Row();tools.Margin=new Thickness(12,0,-7,0);
        var grid=processes=ProcessTable(detailPage);
        var all=Command("All",()=>{appsOnly=false;ownerFilter=null;render();});
        var apps=Command("Apps",()=>{appsOnly=true;ownerFilter=null;render();});
        apps.ToolTip="Processes with a visible window on this desktop";
        var owner=Command("Clear user filter",()=>{ownerFilter=null;render();});
        tools.Children.Add(owner);tools.Children.Add(all);tools.Children.Add(apps);
        FilterBar("Search name, PID, user or window title   (Ctrl+F)",tools);
        var inspector=new StackPanel {Margin=new Thickness(0,12,0,0)};
        var info=Text("",13,Ink,0,1,true);var path=Text("",13,Soft,0,2);
        inspector.Children.Add(info);inspector.Children.Add(path);
        var buttons=Row();buttons.Margin=new Thickness(0,8,0,0);
        var activate=Command("Switch to",()=>WindowAction(grid.Selected,false),"\uE8A7");
        var location=Command("File location",()=>SelectedApp(grid.Selected,false),"\uE8B7");
        var close=Command("Request close",()=>WindowAction(grid.Selected,true));
        var end=Command("End task",()=>SelectedApp(grid.Selected,true),"\uE711");
        end.Foreground=Danger;
        foreach(var b in new[]{activate,location,close,end})buttons.Children.Add(b);
        inspector.Children.Add(buttons);
        Attach(content,inspector,Dock.Bottom);
        Action details=()=>{
            var p=grid.Selected;
            inspector.Visibility=p==null?Visibility.Collapsed:Visibility.Visible;
            if(p==null)return;
            info.Text=p.Name+"    \u00b7    "+p.User+"    \u00b7    "+p.Threads+" threads    \u00b7    "+p.Handles.ToString("N0")+" handles    \u00b7    Started "+p.Started;
            info.ToolTip=(p.Window??p.Kind)+"\n"+info.Text+"\n"+p.Memory+" working set, "+p.Commit+" private";
            path.Text=p.Path??"Image path unavailable";
            path.ToolTip=path.Text;
            activate.IsEnabled=p.Born>0 && p.Window!=null;
            location.IsEnabled=p.Born>0 && p.Path!=null;
            close.IsEnabled=activate.IsEnabled && !p.Glaze;
            end.IsEnabled=close.IsEnabled && p.Path!=null && !p.Path.StartsWith(
                Environment.GetFolderPath(Environment.SpecialFolder.Windows)+"\\",StringComparison.OrdinalIgnoreCase);
        };
        grid.SelectionChanged+=delegate {
            details();
            if(grid.SelectedItem!=null)grid.ScrollIntoView(grid.SelectedItem);
        };
        ShowTable(grid,()=>{if(activate.IsEnabled)WindowAction(grid.Selected,false);});
        render=()=>{
            summary();
            details();
            all.Background=appsOnly?Card:Chosen;apps.Background=appsOnly?Chosen:Card;
            all.Foreground=appsOnly?Ink:(Contrast?SystemColors.HighlightTextBrush:AccentInk);
            apps.Foreground=appsOnly?(Contrast?SystemColors.HighlightTextBrush:AccentInk):Ink;
            owner.Visibility=ownerFilter==null?Visibility.Collapsed:Visibility.Visible;
            owner.ToolTip=ownerFilter;
            if(latest==null) { count.Text="Loading\u2026";return; }
            var q=search.Text.Trim();
            grid.Sync(latest.Rows.Where(p=>(!appsOnly || p.Window!=null) && (ownerFilter==null || p.User==ownerFilter) &&
                (Matches(p.Name,q) || Matches(p.User,q) || p.Id.ToString()==q || Matches(p.Window,q) || Matches(p.Path,q))));
            count.Text=grid.Items.Count==latest.Rows.Count?grid.Items.Count.ToString():grid.Items.Count+" of "+latest.Rows.Count;
        };
    }
}
}
