# Never switch the user's input desktop. Launch the render test on a disposable one.
param([Parameter(Mandatory)][string]$OutputDirectory, [Parameter(Mandatory)][string]$Control)
$ErrorActionPreference='Stop'
$folder=Join-Path $OutputDirectory ("test-"+[Guid]::NewGuid().ToString('N'))
[void][IO.Directory]::CreateDirectory($folder)
$folder=(Resolve-Path -LiteralPath $folder).Path
& "$PSScriptRoot\build.ps1" -OutputDirectory $folder -Tests
Copy-Item -LiteralPath $Control -Destination (Join-Path $folder 'glaze-ctl.exe')
Copy-Item -LiteralPath (Join-Path (Split-Path -Parent $Control) 'glaze-files.exe') -Destination $folder
$results=Join-Path $folder 'results'
[void][IO.Directory]::CreateDirectory($results)
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using System.ComponentModel;
using System.Text;

public static class HiddenDesktop {
    [StructLayout(LayoutKind.Sequential,CharSet=CharSet.Unicode)]
    struct Startup {
        public int size;
        public string reserved,desktop,title;
        public int x,y,w,h,cols,rows,fill,flags;
        public short show,pad;
        public IntPtr data,input,output,err;
    }
    [StructLayout(LayoutKind.Sequential)]
    struct Child { public IntPtr process,thread; public uint pid,tid; }
    [DllImport("user32.dll",CharSet=CharSet.Unicode,SetLastError=true)] static extern IntPtr CreateDesktop(string name,IntPtr dev,IntPtr mode,int flags,uint access,IntPtr security);
    [DllImport("user32.dll")] static extern bool CloseDesktop(IntPtr d);
    [DllImport("kernel32.dll",CharSet=CharSet.Unicode,SetLastError=true)] static extern bool CreateProcess(string file,StringBuilder command,IntPtr p,IntPtr t,bool inherit,uint flags,IntPtr env,string cwd,ref Startup startup,out Child child);
    [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr h);
    [DllImport("kernel32.dll")] static extern uint WaitForSingleObject(IntPtr h,uint ms);
    [DllImport("kernel32.dll")] static extern bool GetExitCodeProcess(IntPtr h,out int code);
    public static int Run(string exe,string results) {
        string name="GlazeTest"+Guid.NewGuid().ToString("N");
        IntPtr desk=CreateDesktop(name,IntPtr.Zero,IntPtr.Zero,0,0x1ff,IntPtr.Zero);
        if (desk==IntPtr.Zero) throw new Win32Exception();
        try {
            var startup=new Startup {size=Marshal.SizeOf(typeof(Startup)),desktop=name};
            Child child;
            if (!CreateProcess(exe,new StringBuilder("\""+exe+"\" --verify \""+results+"\""),
                IntPtr.Zero,IntPtr.Zero,false,0,IntPtr.Zero,results,ref startup,out child)) throw new Win32Exception();
            CloseHandle(child.thread);
            try {
                int code;
                if (WaitForSingleObject(child.process,60000)!=0) throw new TimeoutException();
                if (!GetExitCodeProcess(child.process,out code)) throw new Win32Exception();
                return code;
            } finally { CloseHandle(child.process); }
        } finally { CloseDesktop(desk); }
    }
}
'@
Write-Host $results
$exitCode=[HiddenDesktop]::Run((Join-Path $folder 'glaze-checks.exe'),$results)
if (Test-Path -LiteralPath "$results\error.txt") {Get-Content -LiteralPath "$results\error.txt"}
if ($exitCode) { throw "Test failure ($exitCode)" }
$summary=Get-Content -LiteralPath "$results\summary.txt"
$summary
if ($summary -notcontains 'Explorer taskbar present = False') { throw 'Expected an isolated desktop' }
