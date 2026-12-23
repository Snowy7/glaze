using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;

namespace Glaze {
    /// The open apps of one Glaze folder. They are closed the way their own X does it, so each can
    /// still protect its work.
    internal sealed class OpenApps {
        // The apps people work in; release-common.ps1 has the same list.
        static readonly Dictionary<string, string> Known = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase) {
            { "glaze-studio", "Studio" }, { "glaze-files", "Files" }, { "glaze-photos", "Photos" },
            { "glaze-capture", "Capture" }, { "glaze-media", "Media" }, { "glaze-tasks", "Task Manager" },
            { "glaze-desktop", "Desktop Preview" }, { "glaze-settings", "Settings" },
            { "glaze-notes", "Notes" }, { "glaze-calculator", "Calculator" }, { "glaze-clock", "Clock" }, { "glaze-tools", "System Tools" },
            { "glaze-performance", "Performance" }
        };
        const int AskAgain = 10000, WithoutWindow = 5000;

        sealed class App {
            /// The windows it had before it was first asked. One that comes later is its question.
            public readonly HashSet<IntPtr> Windows = new HashSet<IntPtr>();
            public readonly Dictionary<IntPtr, long> Asked = new Dictionary<IntPtr, long>();
            public long Hidden = -1;
        }

        readonly string root;
        readonly Dictionary<int, App> apps = new Dictionary<int, App>();
        readonly Stopwatch time = Stopwatch.StartNew();

        public OpenApps(string folder) { root = Path.GetFullPath(folder).TrimEnd('\\') + "\\"; }

        /// The open apps' names, such as "Studio and Files", or "" when none is open.
        public string Names() { return Join(Find().Values); }

        static string Join(IEnumerable<string> open) {
            var names = open.Distinct().OrderBy(n => n).ToList();
            if (names.Count < 2) return string.Concat(names);
            return string.Join(", ", names.Take(names.Count - 1)) + " and " + names[names.Count - 1];
        }

        Dictionary<int, string> Find() {
            var open = new Dictionary<int, string>();
            foreach (var process in Process.GetProcesses()) {
                using (process) {
                    string name, path;
                    if (Known.TryGetValue(process.ProcessName, out name) && (path = PathOf(process.Id)) != null &&
                        path.StartsWith(root, StringComparison.OrdinalIgnoreCase)) open[process.Id] = name;
                }
            }
            return open;
        }

        /// One round: asks each window to close, again after a while in case the app was busy, and
        /// ends an app that stays without a window. Returns the names of those still open.
        public string Ask() {
            var open = Find();
            foreach (int gone in apps.Keys.Where(id => !open.ContainsKey(id)).ToList()) apps.Remove(gone);
            var windows = Visible(open);
            long now = time.ElapsedMilliseconds;
            foreach (int id in open.Keys) {
                App app;
                if (!apps.TryGetValue(id, out app)) apps[id] = app = new App();
                List<IntPtr> visible;
                if (!windows.TryGetValue(id, out visible)) {
                    if (app.Hidden < 0) app.Hidden = now;
                    else if (now - app.Hidden > WithoutWindow) End(id);
                    continue;
                }
                app.Hidden = -1;
                if (app.Asked.Count == 0) app.Windows.UnionWith(visible);
                foreach (var window in visible) {
                    long asked;
                    // A disabled one waits for a dialog of its own.
                    if (!app.Windows.Contains(window) || !IsWindowEnabled(window) ||
                        (app.Asked.TryGetValue(window, out asked) && now - asked < AskAgain)) continue;
                    app.Asked[window] = now;
                    PostMessage(window, 0x0010 /* WM_CLOSE */, IntPtr.Zero, IntPtr.Zero);
                }
            }
            return Join(open.Values);
        }

        /// Closes the apps for at most this long. Returns the names of those still open.
        public string Close(int milliseconds) {
            long end = time.ElapsedMilliseconds + milliseconds;
            while (true) {
                string open = Ask();
                if (open.Length == 0 || time.ElapsedMilliseconds >= end) return open;
                Thread.Sleep(150);
            }
        }

        /// Ends them without asking. Returns the names of those Windows does not let us end.
        public string End() {
            foreach (int id in Find().Keys) End(id);
            for (int i = 0; i < 20 && Names().Length != 0; i++) Thread.Sleep(100);
            return Names();
        }

        static void End(int id) {
            try { using (var process = Process.GetProcessById(id)) process.Kill(); }
            catch (ArgumentException) { } // Closed meanwhile.
            catch (InvalidOperationException) { }
            catch (Win32Exception) { } // An administrator's: it is still in Names().
        }

        /// Brings the first one still open to the front, so its question is seen.
        public void Show() {
            foreach (var windows in Visible(Find()).Values) {
                SetForegroundWindow(GetLastActivePopup(windows[windows.Count - 1]));
                return;
            }
        }

        static Dictionary<int, List<IntPtr>> Visible(Dictionary<int, string> open) {
            var windows = new Dictionary<int, List<IntPtr>>();
            EnumWindows((window, data) => {
                int id;
                GetWindowThreadProcessId(window, out id);
                if (!open.ContainsKey(id) || !IsWindowVisible(window)) return true;
                if (!windows.ContainsKey(id)) windows[id] = new List<IntPtr>();
                windows[id].Add(window);
                return true;
            }, IntPtr.Zero);
            return windows;
        }

        /// Also of a program that runs as administrator, unlike `Process.MainModule`.
        static string PathOf(int id) {
            IntPtr process = OpenProcess(0x1000 /* PROCESS_QUERY_LIMITED_INFORMATION */, false, id);
            if (process == IntPtr.Zero) return null;
            try {
                var path = new StringBuilder(1024);
                int length = path.Capacity;
                return QueryFullProcessImageName(process, 0, path, ref length) ? path.ToString() : null;
            } finally { CloseHandle(process); }
        }

        delegate bool Each(IntPtr window, IntPtr data);
        [DllImport("user32.dll")] static extern bool EnumWindows(Each each, IntPtr data);
        [DllImport("user32.dll")] static extern int GetWindowThreadProcessId(IntPtr window, out int process);
        [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr window);
        [DllImport("user32.dll")] static extern bool IsWindowEnabled(IntPtr window);
        [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern bool PostMessage(IntPtr window, int message, IntPtr w, IntPtr l);
        [DllImport("user32.dll")] static extern IntPtr GetLastActivePopup(IntPtr window);
        [DllImport("user32.dll")] static extern bool SetForegroundWindow(IntPtr window);
        [DllImport("kernel32.dll")] static extern IntPtr OpenProcess(int access, bool inherit, int id);
        [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr handle);
        [DllImport("kernel32.dll", CharSet = CharSet.Unicode)] static extern bool QueryFullProcessImageName(IntPtr process, int flags, StringBuilder path, ref int length);
    }
}
