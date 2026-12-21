using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using Microsoft.Win32;

namespace Glaze {
// Local files only. Windows supplies the installed audio and video decoders.
sealed class Player : GlazeWindow {
    [STAThread] static int Main(string[] args) { return Launch(()=>new Player(false,args)); }
    internal static readonly string[] Extensions={".mp4",".m4v",".mp3",".wma",".wmv",".wav",".m4a",".avi",".mov"};
    readonly List<string> playlist=new List<string>();
    readonly MediaElement screen=new MediaElement { LoadedBehavior=MediaState.Manual,
        UnloadedBehavior=MediaState.Close,Stretch=Stretch.Uniform,Volume=0.6 };
    int current;
    bool playing,updating;
    internal bool Opened {get;private set;}
    Action refreshTrack;
    internal Player(bool testing,params string[] files) : base("Glaze Media",980,658,testing,18) {
        Background=Paint("101114",SystemColors.WindowBrush);
        AllowDrop=true;
        Drop+=(s,e)=>Guard(()=>Enqueue(e.Data.GetData(DataFormats.FileDrop) as string[]));
        Closed+=delegate {screen.Close();};
        if(files.Length>0)Loaded+=delegate{ Guard(()=>Enqueue(files)); };
    }
    internal void Enqueue(string[] files) {
        if(files==null)return;
        var playable=files.Where(p=>Extensions.Contains(Path.GetExtension(p),StringComparer.OrdinalIgnoreCase) &&
            File.Exists(p)).Select(Path.GetFullPath).Take(1000-playlist.Count).ToList();
        if(playable.Count==0){message.Text="Choose a supported media file. The queue holds up to 1,000 tracks.";return;}
        int first=playlist.Count;
        playlist.AddRange(playable);
        Play(first);
    }
    void Play(int index) {
        if(index<0 || index>=playlist.Count)return;
        current=index;
        Opened=false;
        screen.Close();
        if(!fixture) {
            screen.Source=new Uri(playlist[index],UriKind.Absolute);
            screen.Play();
        }
        playing=true;
        message.Text="Opening file\u2026";
        refreshTrack();
    }
    void Browse(){
        var dialog=new OpenFileDialog{Filter="Audio and video|"+String.Join(";",Extensions.Select(x=>"*"+x)),Multiselect=true};
        if(dialog.ShowDialog(this)==true)Enqueue(dialog.FileNames);
    }
    static string Time(TimeSpan value) { return value.ToString(value.TotalHours>=1?@"h\:mm\:ss":@"m\:ss"); }
    protected override void LayoutContent() {
        var header=new DockPanel{Margin=new Thickness(0,0,0,12)};
        var name=Text("Media",19,Ink,0,0,true);
        var list=new ListBox {Width=260,Foreground=Ink,Background=Card,BorderThickness=new Thickness(0),
            Visibility=Visibility.Collapsed,Margin=new Thickness(14,0,0,0)};
        ScrollViewer.SetHorizontalScrollBarVisibility(list,ScrollBarVisibility.Disabled);
        var queue=Button("Queue",()=>list.Visibility=list.IsVisible?Visibility.Collapsed:Visibility.Visible,"\uE8FD");
        Attach(header,queue,Dock.Right);
        Attach(header,Button("Open",Browse,"\uE8B7"),Dock.Right);
        header.Children.Add(name);
        Attach(page,header,Dock.Top);
        var controls=new DockPanel {Margin=new Thickness(0,12,0,0)};
        var previous=Button("Previous",()=>Play(current-1));
        var play=Primary("Play",delegate {});
        play.MinWidth=88;
        var next=Button("Next",()=>Play(current+1));
        Attach(controls,previous,Dock.Left);Attach(controls,play,Dock.Left);Attach(controls,next,Dock.Left);
        var sound=new Slider{Width=112,Minimum=0,Maximum=1,Value=screen.Volume,IsMoveToPointEnabled=true,
            VerticalAlignment=VerticalAlignment.Center};
        System.Windows.Automation.AutomationProperties.SetName(sound,"Volume");
        sound.ValueChanged+=delegate {screen.Volume=sound.Value;};
        Attach(controls,sound,Dock.Right);
        var mute=Button("Mute",delegate{});
        mute.Click+=delegate{screen.IsMuted=!screen.IsMuted;mute.Content=screen.IsMuted?"Unmute":"Mute";};
        Attach(controls,mute,Dock.Right);
        var time=Text("0:00  /  0:00",13,Soft,15);
        controls.Children.Add(time);
        Attach(page,controls,Dock.Bottom);
        var progress=new Slider {Minimum=0,Maximum=1,IsEnabled=false,IsMoveToPointEnabled=true,Margin=new Thickness(0,14,0,0)};
        System.Windows.Automation.AutomationProperties.SetName(progress,"Playback position");
        progress.ValueChanged+=delegate{
            if(!updating && progress.IsEnabled)screen.Position=TimeSpan.FromSeconds(progress.Value);
        };
        Attach(page,progress,Dock.Bottom);
        Attach(page,list,Dock.Right);
        var stage=new Grid{Background=Brushes.Black};
        stage.Children.Add(screen);
        var empty=new StackPanel{HorizontalAlignment=HorizontalAlignment.Center,VerticalAlignment=VerticalAlignment.Center};
        empty.Children.Add(Symbol("\uE8D6",56,Accent));
        var song=Text("Drop music or video here",22,Ink,0,14,true);
        song.HorizontalAlignment=HorizontalAlignment.Center;
        empty.Children.Add(song);
        var open=Primary("Choose files",Browse,"\uE8B7");
        open.HorizontalAlignment=HorizontalAlignment.Center;
        open.Margin=new Thickness(0,18,0,0);
        empty.Children.Add(open);
        stage.Children.Add(empty);page.Children.Add(stage);
        Action toggle=()=>{
            if(playlist.Count==0){Guard(Browse);return;}
            if(!Opened){Play(current);return;}
            if(playing)screen.Pause();
            else {
                if(screen.NaturalDuration.HasTimeSpan && screen.Position>=screen.NaturalDuration.TimeSpan)
                    screen.Position=TimeSpan.Zero;
                screen.Play();
            }
            playing=!playing;
            play.Content=playing?"Pause":"Play";
        };
        play.Click+=delegate{Guard(toggle);};
        list.MouseDoubleClick+=delegate{Guard(()=>Play(list.SelectedIndex));};
        refreshTrack=()=>{
            bool loaded=playlist.Count!=0;
            name.Text=loaded?Path.GetFileName(playlist[current]):"Media";
            song.Text=loaded?Path.GetFileNameWithoutExtension(playlist[current]):"Drop music or video here";
            open.Visibility=loaded?Visibility.Collapsed:Visibility.Visible;
            empty.Visibility=screen.HasVideo && Opened?Visibility.Collapsed:Visibility.Visible;
            previous.IsEnabled=current>0; next.IsEnabled=current+1<playlist.Count;
            queue.IsEnabled=loaded;
            play.Content=playing?"Pause":"Play";
            list.ItemsSource=playlist.Select(p=>Path.GetFileName(p)).ToArray();
            list.SelectedIndex=loaded?current:-1;
            progress.IsEnabled=Opened && screen.NaturalDuration.HasTimeSpan;
            updating=true;progress.Value=0;
            if(progress.IsEnabled)progress.Maximum=screen.NaturalDuration.TimeSpan.TotalSeconds;
            updating=false;
            time.Text="0:00  /  0:00";
        };
        screen.MediaOpened+=delegate{
            Opened=true;refreshTrack();message.Text="Space   Play or pause      /      Arrows   Seek 5 s      /      F11   Full screen";
        };
        screen.MediaEnded+=delegate {
            if(current+1<playlist.Count){Play(current+1);return;}
            playing=false;play.Content="Replay";screen.Stop();
        };
        screen.MediaFailed+=(s,e)=>{
            playing=Opened=false;refreshTrack();
            message.Text="Cannot play this file with the installed Windows codecs. Try another file.";
        };
        refresh=()=>{
            if(!progress.IsEnabled || progress.IsMouseCaptureWithin)return;
            updating=true;progress.Value=screen.Position.TotalSeconds;updating=false;
            time.Text=Time(screen.Position)+"  /  "+Time(screen.NaturalDuration.TimeSpan);
        };
        pageKey=e=>{
            if(e.Key==Key.O && Keyboard.Modifiers==ModifierKeys.Control)Guard(Browse);
            else if(e.Key==Key.Space)Guard(toggle);
            else if(e.Key==Key.Enter && list.IsKeyboardFocusWithin)Guard(()=>Play(list.SelectedIndex));
            else if(progress.IsEnabled && (e.Key==Key.Left || e.Key==Key.Right))
                progress.Value+=e.Key==Key.Left?-5:5;
            else return;
            e.Handled=true;
        };
        message.Text="Ctrl+O    Open files      /      Drop files to add to the queue";
        refreshTrack();
        if(!fixture){pulse.Interval=TimeSpan.FromMilliseconds(400);pulse.Start();}
    }
}
}
