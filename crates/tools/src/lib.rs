//! Glaze System Tools. The registry, events, devices and disks, each a page.
mod app;
mod admin;
mod agent;
mod registry;
mod regfile;
mod events;
mod devices;
mod disks;

pub fn main() -> std::process::ExitCode {
    if let Some(code)=glaze_agent::serve(agent::answer){return code}
    let args=std::env::args().skip(1).collect::<Vec<_>>();
    if let [flag,data]=args.as_slice() && flag=="--apply" {
        return std::process::ExitCode::from(match admin::apply(data){Ok(false)=>0,Ok(true)=>2,Err(_)=>1})
    }
    let options = glaze_app::Options {
        single: Some("glaze.tools"),
        title: "System Tools",
        size: (1120.0, 740.0),
        min: (640, 440),
    };
    glaze_app::main(glaze_app::Process::Tools, options, app::App::new)
}
