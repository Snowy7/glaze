using System;
using System.Collections.Generic;
using System.Collections.ObjectModel;
using System.ComponentModel;
using System.Linq;
using System.Windows;
using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Controls.Primitives;
using System.Windows.Data;
using System.Windows.Markup;
using System.Windows.Media;

namespace Glaze {
// Keep the same item, selection and scroll position as a new immutable sample arrives.
// Process keys include creation time so a reused PID can never inherit a selection.
sealed class TaskTable<T> : DataGrid where T:class {
    sealed class Entry : INotifyPropertyChanged {
        public T Data {get;private set;}
        public event PropertyChangedEventHandler PropertyChanged;
        public void Update(T row) {
            if(Data==row)return;
            Data=row;
            if(PropertyChanged!=null)PropertyChanged(this,new PropertyChangedEventArgs("Data"));
        }
    }
    readonly ObservableCollection<Entry> rows=new ObservableCollection<Entry>();
    readonly Dictionary<string,Entry> index=new Dictionary<string,Entry>();
    readonly Func<T,string> key;
    readonly ListCollectionView view;
    internal T Selected {get{return SelectedItem==null?null:((Entry)SelectedItem).Data;}}
    internal T At(int n) {return ((Entry)Items[n]).Data;}

    internal TaskTable(string name,Func<T,string> identity) {
        key=identity;
        AutomationProperties.SetName(this,name);
        AutoGenerateColumns=false;
        IsReadOnly=true;
        CanUserAddRows=CanUserDeleteRows=CanUserResizeRows=CanUserReorderColumns=false;
        HeadersVisibility=DataGridHeadersVisibility.Column;
        SelectionMode=DataGridSelectionMode.Single;
        GridLinesVisibility=DataGridGridLinesVisibility.Horizontal;
        HorizontalGridLinesBrush=GlazeWindow.Separator;
        BorderThickness=new Thickness(0);
        FontSize=13;
        Foreground=GlazeWindow.Ink;
        Background=GlazeWindow.Base;
        RowHeight=36;
        ColumnHeaderHeight=38;
        if(!GlazeWindow.Contrast) {
            RowStyle=(Style)XamlReader.Parse(
                @"<Style xmlns='http://schemas.microsoft.com/winfx/2006/xaml/presentation' TargetType='DataGridRow'>
                    <Setter Property='Background' Value='{DynamicResource Glaze.Base}'/>
                    <Style.Triggers>
                      <Trigger Property='IsMouseOver' Value='True'><Setter Property='Background' Value='{DynamicResource Glaze.Hover}'/></Trigger>
                      <Trigger Property='IsSelected' Value='True'><Setter Property='Background' Value='{DynamicResource Glaze.Chosen}'/></Trigger>
                    </Style.Triggers>
                  </Style>");
            CellStyle=(Style)XamlReader.Parse(
                @"<Style xmlns='http://schemas.microsoft.com/winfx/2006/xaml/presentation' TargetType='DataGridCell'>
                  <Setter Property='Background' Value='Transparent'/><Setter Property='Foreground' Value='{DynamicResource Glaze.Ink}'/>
                  <Setter Property='BorderBrush' Value='Transparent'/>
                  <Style.Triggers>
                    <Trigger Property='IsKeyboardFocusWithin' Value='True'><Setter Property='BorderBrush' Value='{DynamicResource Glaze.Accent}'/></Trigger>
                  </Style.Triggers>
                </Style>");
            ColumnHeaderStyle=(Style)XamlReader.Parse(
                @"<Style xmlns='http://schemas.microsoft.com/winfx/2006/xaml/presentation'
                        xmlns:x='http://schemas.microsoft.com/winfx/2006/xaml' TargetType='DataGridColumnHeader'>
                  <Setter Property='Background' Value='{DynamicResource Glaze.Card}'/><Setter Property='Foreground' Value='{DynamicResource Glaze.Soft}'/>
                  <Setter Property='FontWeight' Value='SemiBold'/>
                  <Setter Property='Focusable' Value='True'/>
                  <Setter Property='Template'><Setter.Value><ControlTemplate TargetType='DataGridColumnHeader'>
                    <Grid>
                      <Border Background='{TemplateBinding Background}' BorderBrush='{TemplateBinding BorderBrush}' BorderThickness='1'>
                        <ContentPresenter Margin='9,0' VerticalAlignment='Center'/>
                      </Border>
                      <Thumb x:Name='PART_LeftHeaderGripper' Width='6' HorizontalAlignment='Left' Opacity='0'/>
                      <Thumb x:Name='PART_RightHeaderGripper' Width='6' HorizontalAlignment='Right' Opacity='0'/>
                    </Grid>
                  </ControlTemplate></Setter.Value></Setter>
                  <Setter Property='BorderBrush' Value='Transparent'/>
                  <Style.Triggers>
                    <Trigger Property='IsMouseOver' Value='True'><Setter Property='Background' Value='{DynamicResource Glaze.Line}'/></Trigger>
                    <Trigger Property='IsKeyboardFocused' Value='True'><Setter Property='BorderBrush' Value='{DynamicResource Glaze.Accent}'/></Trigger>
                  </Style.Triggers>
                </Style>");
        }
        view=(ListCollectionView)CollectionViewSource.GetDefaultView(rows);
        view.IsLiveSorting=true;
        ItemsSource=view;
        Sorting+=(sender,e)=>{
            e.Handled=true;
            Sort(e.Column,e.Column.SortDirection==null ? numeric.Contains(e.Column) :
                 e.Column.SortDirection==ListSortDirection.Ascending);
        };
    }
    readonly HashSet<DataGridColumn> numeric=new HashSet<DataGridColumn>();
    readonly Dictionary<DataGridColumn,string> labels=new Dictionary<DataGridColumn,string>();

    // Square-root scaling keeps small shares distinguishable while leaving the text readable.
    sealed class UsageTint : IValueConverter {
        readonly Brush[] levels=new Brush[21];
        public UsageTint(Brush color) {
            for(int i=0;i<levels.Length;i++) {
                var brush=new SolidColorBrush { Opacity=i/75.0 };
                BindingOperations.SetBinding(brush,SolidColorBrush.ColorProperty,new Binding("Color"){Source=color});
                levels[i]=brush;
            }
        }
        public object Convert(object value,Type target,object parameter,System.Globalization.CultureInfo culture) {
            double percent=value is double?(double)value:0;
            return levels[(int)Math.Round(Math.Sqrt(Math.Min(100,Math.Max(0,percent)))*2)];
        }
        public object ConvertBack(object value,Type target,object parameter,System.Globalization.CultureInfo culture) {
            throw new NotSupportedException();
        }
    }
    internal void Tint(int index,string percent,Brush color) {
        if(GlazeWindow.Contrast)return;
        var style=new Style(typeof(DataGridCell),CellStyle);
        style.Setters.Add(new Setter(BackgroundProperty,new Binding("Data."+percent) {Converter=new UsageTint(color)}));
        Columns[index].CellStyle=style;
    }
    // Negative widths share the remaining space proportionally.
    internal void Column(string title,string property,double width,bool right=false,string sort=null,string help=null,bool icon=false) {
        DataGridColumn col;
        var path="Data."+property;
        if(icon) {
            col=new DataGridTemplateColumn {CellTemplate=(DataTemplate)XamlReader.Parse(
                @"<DataTemplate xmlns='http://schemas.microsoft.com/winfx/2006/xaml/presentation'
                        xmlns:x='http://schemas.microsoft.com/winfx/2006/xaml'>
                  <DockPanel Margin='9,0' VerticalAlignment='Center'>
                    <Grid Width='18' Margin='0,0,9,0'>
                      <Image Source='{Binding Data.Icon}' Width='16' Height='16'/>
                      <TextBlock x:Name='fallback' Visibility='Collapsed' Text='{Binding Data.Glyph}' FontFamily='Segoe Fluent Icons, Segoe MDL2 Assets'
                          FontSize='15' HorizontalAlignment='Center' VerticalAlignment='Center'/>
                    </Grid>
                    <TextBlock Text='{Binding Data.Name}' TextTrimming='CharacterEllipsis' ToolTip='{Binding Data.Name}'/>
                  </DockPanel>
                  <DataTemplate.Triggers><DataTrigger Binding='{Binding Data.Icon}' Value='{x:Null}'>
                    <Setter TargetName='fallback' Property='Visibility' Value='Visible'/>
                  </DataTrigger></DataTemplate.Triggers></DataTemplate>")};
        } else {
            var cell=new Style(typeof(TextBlock));
            cell.Setters.Add(new Setter(VerticalAlignmentProperty,VerticalAlignment.Center));
            cell.Setters.Add(new Setter(TextBlock.TextAlignmentProperty,right?TextAlignment.Right:TextAlignment.Left));
            cell.Setters.Add(new Setter(TextBlock.TextTrimmingProperty,TextTrimming.CharacterEllipsis));
            cell.Setters.Add(new Setter(ToolTipProperty,new Binding(path)));
            cell.Setters.Add(new Setter(MarginProperty,new Thickness(9,0,9,0)));
            col=new DataGridTextColumn {Binding=new Binding(path),ElementStyle=cell};
        }
        col.Header=new TextBlock {Text=title,TextAlignment=right?TextAlignment.Right:TextAlignment.Left,ToolTip=help??title};
        labels[col]=title;
        if(right)numeric.Add(col);
        col.SortMemberPath="Data."+(sort??property);
        col.CanUserSort=true;
        col.Width=width<0?new DataGridLength(-width,DataGridLengthUnitType.Star):new DataGridLength(width);
        col.MinWidth=width<0?132:Math.Min(64,width);
        Columns.Add(col);
    }
    internal void Sort(DataGridColumn column,bool descending) {
        var order=descending?ListSortDirection.Descending:ListSortDirection.Ascending;
        using(view.DeferRefresh()) {
            view.SortDescriptions.Clear();
            view.SortDescriptions.Add(new SortDescription(column.SortMemberPath,order));
            if(column!=Columns[0])view.SortDescriptions.Add(new SortDescription(Columns[0].SortMemberPath,ListSortDirection.Ascending));
        }
        foreach(var pair in labels) {
            bool active=pair.Key==column;
            var label=(TextBlock)pair.Key.Header;
            pair.Key.SortDirection=active?(ListSortDirection?)order:null;
            label.Text=(active && !GlazeWindow.Contrast?(descending?"\u2193  ":"\u2191  "):"")+pair.Value;
            if(!GlazeWindow.Contrast)label.Foreground=active?GlazeWindow.AccentInk:GlazeWindow.Soft;
            AutomationProperties.SetName(label,pair.Value+(active?(descending?" descending":" ascending"):""));
        }
    }
    internal void Sync(IEnumerable<T> items) {
        var seen=new HashSet<string>();
        foreach(var item in items) {
            string id=key(item);
            seen.Add(id);
            Entry entry;
            if(index.TryGetValue(id,out entry))entry.Update(item);
            else {
                entry=new Entry();
                entry.Update(item);
                index.Add(id,entry);
                rows.Add(entry);
            }
        }
        if(seen.Count==index.Count)return;
        foreach(string id in index.Keys.Where(k=>!seen.Contains(k)).ToList()) {
            rows.Remove(index[id]);
            index.Remove(id);
        }
    }
}
}
