// Shared WPF primitives only. Each application has its own executable, entry point and window.
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using System.Windows;
using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Threading;

namespace Glaze {
abstract class GlazeWindow : Window {
    internal static readonly string Home = AppDomain.CurrentDomain.BaseDirectory;
    internal static readonly bool Contrast = SystemParameters.HighContrast;
    internal static Brush Paint(string rgb, Brush fallback) {
        if (Contrast) return fallback;
        var b = (SolidColorBrush)new BrushConverter().ConvertFromString("#" + rgb);
        b.Freeze();
        return b;
    }
    internal static readonly Brush Base = Paint("141518", SystemColors.WindowBrush);
    internal static readonly Brush Rail = Paint("101114", SystemColors.WindowBrush);
    internal static readonly Brush Card = Paint("202126", SystemColors.ControlBrush);
    internal static readonly Brush Line = Paint("33353C", SystemColors.WindowTextBrush);
    internal static readonly Brush Ink = Paint("F5F5F7", SystemColors.WindowTextBrush);
    internal static readonly Brush Soft = Paint("B3B6C1", SystemColors.WindowTextBrush);
    internal static readonly Brush Accent = Paint("A9C8FF", SystemColors.HotTrackBrush);
    internal static readonly Brush Chosen = Paint("2B3445", SystemColors.HighlightBrush);
    internal static readonly Brush Danger = Paint("FFAAAB", SystemColors.WindowTextBrush);
    internal readonly DockPanel page = new DockPanel();
    internal readonly TextBlock message = Text("", 12, Soft);
    internal readonly DispatcherTimer pulse = new DispatcherTimer { Interval = TimeSpan.FromSeconds(2) };
    internal readonly bool fixture;
    internal int generation;
    internal Action refresh;
    internal Action<KeyEventArgs> pageKey;
    internal TextBox search;
    WindowState previous;
    bool full;
    [DllImport("dwmapi.dll")] static extern int DwmSetWindowAttribute(IntPtr window, int id, ref int value, int size);

    // The initial page and test harness can start work before the first dispatcher frame.
    internal static Application StartApplication() {
        var app = new Application();
        System.Threading.SynchronizationContext.SetSynchronizationContext(
            new DispatcherSynchronizationContext(app.Dispatcher));
        return app;
    }

    protected static int Launch(Func<GlazeWindow> create) {
        try {
            var app = StartApplication();
            return app.Run(create());
        } catch (Exception e) {
            MessageBox.Show(e.Message,"Glaze",MessageBoxButton.OK,MessageBoxImage.Error);
            return 1;
        }
    }
    internal readonly DockPanel body;
    protected GlazeWindow(string title,double width,double height,bool testing, double inset=24) {
        Title = title;
        fixture = testing;
        Background = Base;
        Foreground = Ink;
        FontFamily = new FontFamily("Segoe UI");
        FontSize = 14;
        Width = Math.Min(width, SystemParameters.WorkArea.Width);
        Height = Math.Min(height, SystemParameters.WorkArea.Height);
        MinWidth = Math.Min(Math.Min(width,720), Width);
        MinHeight = Math.Min(Math.Min(height,480), Height);
        UseLayoutRounding = true;
        WindowStartupLocation = WindowStartupLocation.CenterScreen;
        SourceInitialized += delegate {
            int dark = 1;
            if (!Contrast) DwmSetWindowAttribute(new WindowInteropHelper(this).Handle, 20, ref dark, sizeof(int));
        };
        if (!Contrast) Resources.Add(typeof(System.Windows.Controls.Primitives.ScrollBar), ScrollStyle);
        body = new DockPanel { Margin = new Thickness(inset,inset,inset,10) };
        Content = body;
        message.TextTrimming = TextTrimming.CharacterEllipsis;
        message.Margin = new Thickness(0, 10, 0, 0);
        message.Height = 22;
        message.SetValue(AutomationProperties.LiveSettingProperty, AutomationLiveSetting.Polite);
        Attach(body, message, Dock.Bottom);
        body.Children.Add(page);
        pulse.Tick += delegate { if (WindowState != WindowState.Minimized && refresh != null) refresh(); };
        Closed += delegate { generation++; pulse.Stop(); };
        Loaded += delegate { Rebuild(); };
        PreviewKeyDown += OnKey;
    }

    void OnKey(object sender, KeyEventArgs e) {
        if (e.Key == Key.F11 || (e.Key == Key.Escape && full)) {
            full = !full;
            if (full) previous = WindowState;
            WindowState = WindowState.Normal;
            WindowStyle = full ? WindowStyle.None : WindowStyle.SingleBorderWindow;
            WindowState = full ? WindowState.Maximized : previous;
            e.Handled = true;
        } else if (Keyboard.Modifiers == ModifierKeys.Control && e.Key == Key.F && search != null) {
            search.Focus(); search.SelectAll(); e.Handled = true;
        } else if (e.Key == Key.Escape && search != null && search.Text.Length > 0) {
            search.Clear(); e.Handled = true;
        } else if (pageKey != null) pageKey(e);
    }

    protected abstract void LayoutContent();
    internal void Rebuild() {
        generation++;
        pulse.Stop();
        refresh=null; pageKey=null; search=null;
        message.Text="";
        page.Children.Clear();
        LayoutContent();
    }
    internal Button Primary(string label,Action action,string glyph=null) {
        var b=Button(label,action,glyph);
        b.Background=Accent;
        b.Foreground=Contrast ? SystemColors.HighlightTextBrush : Rail;
        return b;
    }
    internal static void Attach(DockPanel panel, UIElement item, Dock dock) {
        DockPanel.SetDock(item, dock); panel.Children.Add(item);
    }
    internal static StackPanel Row() { return new StackPanel { Orientation = Orientation.Horizontal }; }
    internal static TextBlock Text(string title, double size, Brush color, double x = 0, double y = 0, bool bold = false) {
        return new TextBlock { Text = title, FontSize = size, Foreground = color,
            FontWeight = bold ? FontWeights.SemiBold : FontWeights.Normal, VerticalAlignment = VerticalAlignment.Center,
            Margin = new Thickness(x,y,x,y), TextTrimming = TextTrimming.CharacterEllipsis };
    }
    internal static TextBlock Symbol(string glyph, double size, Brush color) {
        var t = Text(glyph, size, color);
        if (color == null) t.ClearValue(TextBlock.ForegroundProperty);
        t.FontFamily = new FontFamily("Segoe Fluent Icons, Segoe MDL2 Assets");
        return t;
    }
    internal static Border Panel(UIElement content, double pad = 16) {
        return new Border { Background = Card, Padding = new Thickness(pad), CornerRadius = new CornerRadius(12),
            Child = content, Margin = new Thickness(0, 0, 0, 12) };
    }
    internal static readonly Style ScrollStyle = (Style)System.Windows.Markup.XamlReader.Parse(
        @"<Style xmlns='http://schemas.microsoft.com/winfx/2006/xaml/presentation'
                  xmlns:x='http://schemas.microsoft.com/winfx/2006/xaml' TargetType='ScrollBar'>
          <Style.Triggers><Trigger Property='Orientation' Value='Vertical'>
            <Setter Property='Width' Value='12'/>
            <Setter Property='Template'><Setter.Value><ControlTemplate TargetType='ScrollBar'>
              <Track x:Name='PART_Track' IsDirectionReversed='True' Orientation='Vertical'>
                <Track.DecreaseRepeatButton><RepeatButton Command='ScrollBar.PageUpCommand' Opacity='0'/></Track.DecreaseRepeatButton>
                <Track.Thumb><Thumb Background='#555962'><Thumb.Template><ControlTemplate TargetType='Thumb'>
                  <Border Background='{TemplateBinding Background}' Margin='3,2' CornerRadius='3'/>
                  <ControlTemplate.Triggers><Trigger Property='IsMouseOver' Value='True'>
                    <Setter Property='Background' Value='#999DA8'/>
                  </Trigger></ControlTemplate.Triggers>
                </ControlTemplate></Thumb.Template></Thumb></Track.Thumb>
                <Track.IncreaseRepeatButton><RepeatButton Command='ScrollBar.PageDownCommand' Opacity='0'/></Track.IncreaseRepeatButton>
              </Track>
            </ControlTemplate></Setter.Value></Setter>
          </Trigger></Style.Triggers>
        </Style>");
    internal static readonly ControlTemplate ButtonShape = (ControlTemplate)System.Windows.Markup.XamlReader.Parse(
        @"<ControlTemplate xmlns='http://schemas.microsoft.com/winfx/2006/xaml/presentation' TargetType='Button'>
        <Border Background='{TemplateBinding Background}' BorderThickness='1' BorderBrush='Transparent' CornerRadius='8' x:Name='frame' xmlns:x='http://schemas.microsoft.com/winfx/2006/xaml'>
          <ContentPresenter Margin='{TemplateBinding Padding}' HorizontalAlignment='{TemplateBinding HorizontalContentAlignment}' VerticalAlignment='Center'/>
        </Border>
        <ControlTemplate.Triggers>
          <Trigger Property='IsMouseOver' Value='True'><Setter TargetName='frame' Property='BorderBrush' Value='#858997'/></Trigger>
          <Trigger Property='IsPressed' Value='True'><Setter TargetName='frame' Property='Opacity' Value='0.65'/></Trigger>
          <Trigger Property='IsKeyboardFocused' Value='True'><Setter TargetName='frame' Property='BorderBrush' Value='#91B7FF'/></Trigger>
          <Trigger Property='IsEnabled' Value='False'><Setter TargetName='frame' Property='Opacity' Value='0.5'/></Trigger>
        </ControlTemplate.Triggers></ControlTemplate>");
    internal Button Button(string label, Action action, string glyph = null) {
        var b = new Button { Background = Line, Foreground = Ink, Padding = new Thickness(12,8,12,8),
            Margin = new Thickness(0,0,7,0), MinHeight = 34, Cursor = Cursors.Hand, Content = label };
        if (!Contrast) b.Template = ButtonShape;
        if (!String.IsNullOrEmpty(glyph)) {
            var row = Row();
            row.Children.Add(Symbol(glyph,16,null));
            var t = new TextBlock { Text = label, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(12,0,0,0) };
            row.Children.Add(t);
            b.Content = row;
        }
        AutomationProperties.SetName(b, label);
        b.Click += delegate { Guard(action); };
        return b;
    }
    internal void Guard(Action action) {
        try { action(); }
        catch (Exception ex) { message.Text = ex.Message; }
    }
    internal void Header(string title, string detail) {
        Attach(page, Text(title, 27, Ink, 0, 0, true), Dock.Top);
        var info = Text(detail, 13, Soft);
        info.Margin = new Thickness(0, 6, 0, 20);
        Attach(page, info, Dock.Top);
    }
    internal TextBox Search(string name, Action<string> filter) {
        var line = new DockPanel();
        Attach(line, Symbol("\uE721", 18, Soft), Dock.Left);
        search = new TextBox { Background = Brushes.Transparent, Foreground = Ink, FontSize = 17,
            CaretBrush = Accent, BorderThickness = new Thickness(0), Padding = new Thickness(10,0,0,0) };
        AutomationProperties.SetName(search, name);
        search.TextChanged += (s,e) => filter(((TextBox)s).Text.Trim());
        var hint = Text(name, 17, Soft, 13);
        hint.IsHitTestVisible = false;
        search.TextChanged += (s,e) => hint.Visibility = ((TextBox)s).Text.Length == 0 ? Visibility.Visible : Visibility.Collapsed;
        var input = new Grid(); input.Children.Add(hint); input.Children.Add(search);
        line.Children.Add(input);
        Attach(page, Panel(line, 12), Dock.Top);
        var box = search;
        if (!fixture) Dispatcher.BeginInvoke(new Action(() => { if (search == box) box.Focus(); }));
        return box;
    }
    internal static void RunFile(string name, string args = "") {
        var file = Path.Combine(Home, name);
        if (!File.Exists(file)) throw new FileNotFoundException("Reinstall Glaze to restore " + name);
        Process.Start(new ProcessStartInfo(file, args) { UseShellExecute = false, WorkingDirectory = Home });
    }
    internal static void Open(string target) {
        Process.Start(new ProcessStartInfo(target) { UseShellExecute = true });
    }
    internal static ScrollViewer Scroller(UIElement child) {
        return new ScrollViewer { VerticalScrollBarVisibility = ScrollBarVisibility.Auto, Content = child };
    }
}
}
