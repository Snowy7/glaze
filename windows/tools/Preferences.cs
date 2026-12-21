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
abstract class EditableWindow : GlazeWindow {
    protected EditableWindow(string title,double width,double height,bool testing) : base(title,width,height,testing) {}
    // Only fixed commands, state tokens and history IDs cross this process boundary.
    // User-facing options are passed as JSON over stdin.
    internal string testProfile = null;
    internal string lastChange;
    bool editing;

    internal static object Get(object root, string path) {
        foreach (var key in path.Trim('/').Split('/')) {
            var doc = root as Json;
            if (doc == null || !doc.TryGetValue(key, out root)) return null;
        }
        return root;
    }
    internal Json Control(string args, string input = null) {
        if (fixture && testProfile == null) throw new InvalidOperationException("Missing disposable profile.");
        string prefix = testProfile == null ? "" : "--config-dir \"" + testProfile + "\" ";
        var info = new ProcessStartInfo(Path.Combine(Home, "glaze-ctl.exe"), prefix + "--compact " + args) {
            UseShellExecute = false, CreateNoWindow = true, RedirectStandardOutput = true,
            StandardOutputEncoding = Encoding.UTF8, RedirectStandardInput = true
        };
        using (var p = Process.Start(info)) {
            var output = p.StandardOutput.ReadToEndAsync();
            if (input != null) p.StandardInput.Write(input);
            p.StandardInput.Close();
            if (!p.WaitForExit(8000)) {
                // A launched write may be finishing its rollback. Never interrupt that write.
                throw new TimeoutException("The settings operation is still finishing. Refresh before making more edits.");
            }
            var json = new JavaScriptSerializer { MaxJsonLength = 8388608 }.Deserialize<Json>(output.Result);
            if (p.ExitCode != 0 || !Object.Equals(Get(json, "ok"), true))
                throw new InvalidOperationException(Convert.ToString(Get(json, "error/message")) + "  Refresh settings and try again.");
            return json;
        }
    }

    internal static Json Set(string path, object value) {
        var op = new Json { {"doc","config"}, {"op",value == null ? "remove" : "set"}, {"path",path} };
        if (value != null) op.Add("value",value);
        return op;
    }
    internal static string Patch(string title, Json[] changes) {
        return new JavaScriptSerializer().Serialize(new {summary = title, ops = changes});
    }
    internal async void Apply(string title, params Json[] changes) {
        if (editing || fixture) return;
        bool undo = changes.Length == 0;
        if (undo && String.IsNullOrEmpty(lastChange)) return;
        string action = undo ? "undo --id " + lastChange : "patch --stdin";
        string payload = undo ? null : Patch(title, changes);
        editing = true;
        try {
            var current = generation;
            var plan = await Task.Run(() => Control(action, payload));
            if (generation != current || !IsVisible) return;
            if (Object.Equals(Get(plan,"noop"),true)) { message.Text = "Already set."; return; }
            string token = (string)plan["expected_state"];
            if (undo && !Object.Equals(Get(plan,"matches_recorded_after"),true))
                throw new InvalidOperationException("Settings changed since this edit. Undo cancelled.");
            string details = undo ? "Undo " + Get(plan, "summary") + "?" : title + "?\n\n" +
                String.Join("\n",changes.Select(op => PreferenceName((string)op["path"]) + "    " +
                    (op.ContainsKey("value") ? Convert.ToString(op["value"]) : "Default")));
            if (MessageBox.Show(this, details, "Review settings", MessageBoxButton.OKCancel,
                    MessageBoxImage.Question, MessageBoxResult.Cancel) != MessageBoxResult.OK) return;
            var result = await Task.Run(() => Control(action + " --apply --expected-state " + token, payload));
            lastChange = undo ? null : (string)Get(result,"history_id");
            if (IsVisible) Rebuild();
            message.Text = undo ? "Change undone." : "Saved. Undo is available in this window.";
        } catch (Exception e) { message.Text = e.Message; }
        finally { editing = false; }
    }

    static string PreferenceName(string path) {
        return path.Split('/').Last().Replace('_',' ');
    }
}
}
