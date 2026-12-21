using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using System.Web.Script.Serialization;
using Microsoft.Win32.SafeHandles;

namespace Glaze {
// One reversible, user-selected folder. No change to Windows Search startup or its catalog.
// Use the same file handle for the identity check and the attribute update.
static class Indexing {
    [StructLayout(LayoutKind.Sequential)]
    struct FileInfo {
        public uint Attributes;
        public System.Runtime.InteropServices.ComTypes.FILETIME Created,Accessed,Modified;
        public uint Volume,SizeHigh,SizeLow,Links,High,Low;
        public string Id {get{return Volume+"-"+High+"-"+Low+"-"+Created.dwHighDateTime+"-"+Created.dwLowDateTime;}}
    }
    [StructLayout(LayoutKind.Sequential)]
    struct BasicInfo {public long Created,Accessed,Modified,Changed; public uint Attributes;}
    [DllImport("kernel32.dll",CharSet=CharSet.Unicode,SetLastError=true)]
    static extern SafeFileHandle CreateFile(string path,uint access,uint sharing,IntPtr security,uint disposition,uint flags,IntPtr template);
    [DllImport("kernel32.dll",SetLastError=true)]
    static extern bool GetFileInformationByHandle(SafeFileHandle handle,out FileInfo info);
    [DllImport("kernel32.dll",SetLastError=true)]
    static extern bool SetFileInformationByHandle(SafeFileHandle handle,int kind,ref BasicInfo value,int size);

    const uint Exclude=(uint)FileAttributes.NotContentIndexed;
    const uint Skip=(uint)(FileAttributes.System|FileAttributes.Offline|FileAttributes.ReparsePoint|FileAttributes.Temporary);
    internal sealed class Plan {
        public string Folder {get;set;}
        public Dictionary<string,string> Ids {get;set;}
        public long Bytes {get;set;}
    }
    static void CheckFolder(string folder) {
        var dir=new DirectoryInfo(folder);
        if(dir.Parent==null || new DriveInfo(dir.Root.FullName).DriveType!=DriveType.Fixed)
            throw new IOException("Choose a folder on a local drive.");
        for(var d=dir;d!=null && d.Parent!=null;d=d.Parent) {
            if((d.Attributes & FileAttributes.ReparsePoint)!=0 ||
                String.Equals(d.FullName,Environment.GetFolderPath(Environment.SpecialFolder.Windows),StringComparison.OrdinalIgnoreCase))
                throw new IOException("Choose a local folder outside Windows and linked folders.");
        }
    }
    static SafeFileHandle Open(string path,bool write,out FileInfo info) {
        var h=CreateFile(path,write?0x180u:0x80u,3,IntPtr.Zero,3,0x02200000,IntPtr.Zero);
        if(h.IsInvalid || !GetFileInformationByHandle(h,out info)){
            int code=Marshal.GetLastWin32Error();h.Dispose();throw new Win32Exception(code);
        }
        return h;
    }
    internal static Plan Review(string folder) {
        folder=Path.GetFullPath(folder);
        CheckFolder(folder);
        var p=new Plan {Folder=folder,Ids=new Dictionary<string,string>()};
        int seen=0;
        foreach(var file in Directory.EnumerateFiles(folder).PrependFolder(folder)){
            if(++seen>2049)throw new IOException("Choose a folder with at most 2,048 files.");
            FileInfo info;
            using(Open(file,false,out info)) {
                if((info.Attributes & (Skip|Exclude))!=0 || (file!=folder && info.Links!=1))continue;
                p.Ids.Add(file==folder?"":Path.GetFileName(file),info.Id);
                if(file!=folder)p.Bytes+=((long)info.SizeHigh<<32)+info.SizeLow;
            }
        }
        return p;
    }
    static IEnumerable<string> PrependFolder(this IEnumerable<string> entries,string folder) {
        yield return folder;
        foreach(var file in entries)yield return file;
    }
    internal static Plan Read(string journal) {
        return new JavaScriptSerializer().Deserialize<Plan>(File.ReadAllText(journal));
    }
    static void Set(Plan plan,bool exclude) {
        CheckFolder(plan.Folder);
        var errors=new List<string>();
        foreach(var item in plan.Ids) {
            var leaf=item.Key;
            if(leaf=="." || leaf==".." || leaf.Contains(":") || Path.GetFileName(leaf)!=leaf)
                throw new IOException("Invalid index history entry.");
            string path=leaf==""?plan.Folder:Path.Combine(plan.Folder,leaf);
            FileInfo info;
            try {
                using(var h=Open(path,true,out info)) {
                    if(info.Id!=item.Value || (info.Attributes & Skip)!=0 || (leaf!="" && info.Links!=1)) {
                        if(exclude)throw new IOException("The folder changed. Review it again.");
                        continue; // Never modify a different file at a reused name.
                    }
                    if(((info.Attributes & Exclude)!=0)==exclude)continue;
                    uint flags=(info.Attributes^Exclude)&~(uint)(FileAttributes.Normal|FileAttributes.Directory);
                    var change=new BasicInfo{Attributes=flags==0?(uint)FileAttributes.Normal:flags};
                    if(!SetFileInformationByHandle(h,0,ref change,Marshal.SizeOf(typeof(BasicInfo))))
                        throw new Win32Exception();
                }
            } catch(Win32Exception ex) {
                if(exclude)throw;
                if(ex.NativeErrorCode!=2 && ex.NativeErrorCode!=3)errors.Add(ex.Message);
            }
        }
        if(errors.Count>0)throw new IOException("Restore incomplete. Retry after closing busy files. "+errors[0]);
    }
    internal static void Apply(string journal,Plan plan) {
        Directory.CreateDirectory(Path.GetDirectoryName(journal));
        var pending=journal+"."+Guid.NewGuid().ToString("N")+".tmp";
        try {
            File.WriteAllText(pending,new JavaScriptSerializer().Serialize(plan));
            File.Move(pending,journal);
        } finally {if(File.Exists(pending))File.Delete(pending);}
        try { Set(plan,true); }
        catch { Restore(journal,plan);throw; }
    }
    internal static void Restore(string journal,Plan plan) {
        if(File.ReadAllText(journal)!=new JavaScriptSerializer().Serialize(plan))
            throw new IOException("Index history changed. Please review again.");
        Set(plan,false);
        File.Delete(journal);
    }
}
}
