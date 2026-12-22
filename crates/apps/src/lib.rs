//! `glaze_apps.dll`: the code of every Glaze app, once. A program in `src/bin` loads it from its
//! own folder and calls the function named after its app.
#![feature(exitcode_exit_method)]

macro_rules! apps {
    ($($name:ident => $main:path),* $(,)?) => {
        $(
            /// Runs the app as this process's `main`, and ends the process.
            #[unsafe(no_mangle)]
            pub extern "C" fn $name() -> ! {
                $main().exit_process()
            }
        )*
    };
}

apps! {
    glaze_capture => glaze_capture::main,
    glaze_desktop => glaze_session::main,
    glaze_files => glaze_files::main,
    glaze_media => glaze_media::main,
    glaze_photos => glaze_photos::main,
    glaze_studio => glaze_studio::main,
    glaze_tasks => glaze_tasks::main,
}
