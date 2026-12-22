using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.IO.Compression;
using System.Reflection;
using System.Security.Principal;
using System.Threading;
using System.Threading.Tasks;
using System.Windows.Forms;

namespace Glaze {
    internal static class Installer {
        // The apps people work in. install.ps1 refuses to run while one is open
        // (Assert-GlazeSessionsClosed has the same list), so Setup offers to close them first.
        static readonly Dictionary<string, string> Apps = new Dictionary<string, string> {
            { "glaze-studio", "Studio" }, { "glaze-files", "Files" }, { "glaze-photos", "Photos" },
            { "glaze-capture", "Capture" }, { "glaze-media", "Media" }, { "glaze-tasks", "Task Manager" },
            { "glaze-desktop", "Desktop Preview" }, { "glaze-settings", "Settings" },
            { "glaze-notepad", "Notepad" }, { "glaze-calculator", "Calculator" }, { "glaze-tools", "System Tools" },
            { "glaze-performance", "Performance" }
        };

        static List<Process> OpenApps(string folder) {
            string root = Path.GetFullPath(folder).TrimEnd('\\') + "\\";
            var open = new List<Process>();
            foreach (string name in Apps.Keys) {
                foreach (var app in Process.GetProcessesByName(name)) {
                    try {
                        if (app.MainModule.FileName.StartsWith(root, StringComparison.OrdinalIgnoreCase)) open.Add(app);
                    } catch (Win32Exception) { // Another user's, or closing.
                    } catch (InvalidOperationException) { }
                }
            }
            return open;
        }

        /// The open apps' names, such as "Studio and Files", or "" when none is open.
        internal static string OpenNames(string folder) {
            var names = new List<string>();
            foreach (var app in OpenApps(folder)) {
                string name = Apps[app.ProcessName.ToLowerInvariant()];
                if (!names.Contains(name)) names.Add(name);
            }
            if (names.Count < 2) return string.Concat(names);
            return string.Join(", ", names.GetRange(0, names.Count - 1)) + " and " + names[names.Count - 1];
        }

        /// Asks every window once to close, as its X does, so an app can still protect its work.
        /// Never ends a program. Returns the names of the apps that stay open.
        internal static string CloseApps(string folder, int milliseconds) {
            var asked = new HashSet<IntPtr>();
            var time = Stopwatch.StartNew();
            while (true) {
                foreach (var app in OpenApps(folder)) {
                    try {
                        if (app.MainWindowHandle != IntPtr.Zero && asked.Add(app.MainWindowHandle)) app.CloseMainWindow();
                    } catch (InvalidOperationException) { } // Closed meanwhile.
                }
                string open = OpenNames(folder);
                if (open.Length == 0 || time.ElapsedMilliseconds >= milliseconds) return open;
                Thread.Sleep(200);
            }
        }

        internal static string Extract(string work) {
            using (var data = Assembly.GetExecutingAssembly().GetManifestResourceStream("Glaze.zip"))
            using (var zip = new ZipArchive(data, ZipArchiveMode.Read)) {
                zip.ExtractToDirectory(work);
            }
            return Path.Combine(work, "Glaze-" + SetupWindow.VersionName + "-windows-x64");
        }

        static void Install(string root) {
            var shell = Path.Combine(Environment.SystemDirectory, @"WindowsPowerShell\v1.0\powershell.exe");
            // Only the message reaches the person, without PowerShell's position and category lines.
            var info = new ProcessStartInfo(shell, "-NoProfile -NonInteractive -ExecutionPolicy Bypass -Command \"try { & '" +
                Path.Combine(root, "install.ps1").Replace("'", "''") +
                "'; exit 0 } catch { [Console]::Error.WriteLine($_.Exception.Message); exit 1 }\"") {
                UseShellExecute = false, CreateNoWindow = true, WorkingDirectory = root,
                RedirectStandardError = true, RedirectStandardOutput = true
            };
            using (var child = Process.Start(info)) {
                var output = child.StandardOutput.ReadToEndAsync();
                var errors = child.StandardError.ReadToEndAsync();
                child.WaitForExit();
                string error = errors.Result.Trim();
                if (child.ExitCode != 0) {
                    if (error.Length == 0) error = output.Result.Trim();
                    if (error.Length > 1200) error = error.Substring(0, 1200);
                    throw new InvalidOperationException("Setup could not finish.\n\n" + error);
                }
            }
        }

        public static int Run(SetupWindow window) {
            if (new WindowsPrincipal(WindowsIdentity.GetCurrent()).IsInRole(WindowsBuiltInRole.Administrator))
                throw new InvalidOperationException("Run Glaze Setup as your regular Windows user.");
            string folder = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
                                         "Programs", "Glaze");
            bool upgrade = File.Exists(Path.Combine(folder, "glaze-install.json"));
            window.Text = "Glaze Setup";
            window.Stage(upgrade ? "Update Glaze" : "Install Glaze",
                upgrade ? "Setup restarts the bars and widgets and keeps your settings. It asks before it closes an open Glaze app."
                        : "Install Glaze for your Windows account. Glaze will start at sign-in. Setup opens automatically so you can choose your desktop.",
                folder, upgrade ? "Update" : "Install", () => Start(window, folder));
            Application.Run(window);
            return 0;
        }

        static async Task Start(SetupWindow window, string folder) {
            string open = OpenNames(folder);
            if (open.Length == 0) { await Unpack(window, folder); return; }
            window.Stage("Close open Glaze apps?",
                "Still open: " + open + ". Setup can close " + (open.Contains(" and ") ? "them" : "it") + " and then update Glaze. Save your work first: " +
                "an unfinished wallpaper in Studio is lost when Studio closes.",
                folder, "Close and update", async delegate {
                    window.Report("Closing " + open + "...");
                    string left = await Task.Run(() => CloseApps(folder, 10000));
                    if (left.Length != 0)
                        throw new InvalidOperationException("Still open: " + left + ".\n\nIt may be asking about unsaved work or still copying files. " +
                            "Finish there and close it, then click Close and update again.\n\nIf you can't find its window, end it in Task Manager.");
                    await Unpack(window, folder);
                });
        }

        static async Task Unpack(SetupWindow window, string folder) {
            string work = Path.Combine(Path.GetTempPath(), "GlazeSetup-" + Guid.NewGuid().ToString("N"));
            try {
                window.Report("Unpacking Glaze...");
                string root = await Task.Run(() => Extract(work));
                window.Report("Checking files, installing Glaze and preparing widgets...");
                await Task.Run(() => Install(root));
                window.Stage("Glaze is ready", "Opening Glaze Studio.", folder, "Done", null);
                window.Close();
            } finally {
                try { if (Directory.Exists(work)) Directory.Delete(work, true); }
                catch (IOException) { }
                catch (UnauthorizedAccessException) { }
            }
        }
    }
}
