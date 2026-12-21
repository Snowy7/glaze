using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Linq;
using System.Runtime.InteropServices;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;

namespace Glaze {
sealed class Sample {
        public int Id;
        public string Name;
        public long Born, CpuTicks, Bytes, PrivateBytes;
        public double Cpu = -1;
        public double MiB { get { return Bytes / 1048576.0; } }
        public bool Glaze;
        public bool Same(Sample s) { return s != null && Id == s.Id && Born == s.Born; }
    }
    sealed class Snapshot {
    [DllImport("kernel32.dll")] static extern bool GetSystemTimes(out long idle, out long kernel, out long user);

        internal static string Percent(double value) { return value < 0 ? "\u2014" : value.ToString("0.0") + "%"; }
#if TOOL_TESTS
    internal static Snapshot Fixture() {
        var sample = new Snapshot { Cpu=18.4 };
        int n=0;
        foreach (var name in new[]{"glaze-shell","glaze-wallpaper","glaze-index","glaze-plugins","glaze-core","glaze-guard","Photos","Terminal","Calculator","Notes","Music","Calendar"}) {
            sample.Rows.Add(new Sample {Name=name,Id=1019+291*n,PrivateBytes=(long)(180.0/(n+1)*1048576),Bytes=(long)(158.7/(n+1)*1048576),
                Cpu=1.2/(1+n),Glaze=name.StartsWith("glaze-")});
            n++;
        }
        return sample;
    }

#else
        internal static Snapshot Fixture() { throw new InvalidOperationException(); }
#endif
        public long Idle, Total;
        public double Cpu = -1;
        public List<Sample> Rows = new List<Sample>();
        public static Snapshot Read(Snapshot prior, ICollection<int> hosts=null,bool all=true) {
            var state = new Snapshot();
            long kernel, user;
            if (!GetSystemTimes(out state.Idle, out kernel, out user)) throw new InvalidOperationException("CPU counters unavailable.");
            state.Total = kernel + user;
            long delta = prior == null ? 0 : state.Total - prior.Total;
            if (delta > 0) state.Cpu = 100.0 * (delta - (state.Idle - prior.Idle)) / delta;
            var old = prior == null ? new Dictionary<int,Sample>() : prior.Rows.ToDictionary(s => s.Id);
            foreach (var p in Process.GetProcesses()) using (p) {
                if (p.Id == 0) continue;
                try {
                    if(!all && !p.ProcessName.StartsWith("glaze-",StringComparison.OrdinalIgnoreCase)
                        && (hosts==null || !hosts.Contains(p.Id)))continue;
                    var s = new Sample {Id = p.Id, Name = p.ProcessName, Bytes = p.WorkingSet64, PrivateBytes=p.PrivateMemorySize64};
                    state.Rows.Add(s);
                    s.Born = p.StartTime.ToUniversalTime().Ticks;
                    s.CpuTicks = p.TotalProcessorTime.Ticks;
                    Sample last;
                    if (delta > 0 && old.TryGetValue(p.Id,out last) && s.Same(last) && last.Born>0)
                        s.Cpu = Math.Min(100, Math.Max(0, 100.0 * (s.CpuTicks - last.CpuTicks) / delta));
                    if (s.Name.StartsWith("glaze-",StringComparison.OrdinalIgnoreCase)) {
                        s.Glaze = p.MainModule.FileName.StartsWith(GlazeWindow.Home,StringComparison.OrdinalIgnoreCase);
                    }
                } catch (System.ComponentModel.Win32Exception) { }
                  catch (InvalidOperationException) { }
                  catch (NotSupportedException) { }
            }
            return state;
        }
    }
}
