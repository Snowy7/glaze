//! `glaze_apps.dll`: the code of every Glaze app and of the shell, once. A program in `src/bin` loads it from its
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
    glaze_calculator => glaze_calculator::main,
    glaze_capture => glaze_capture::main,
    glaze_clock => glaze_clock::main,
    glaze_desktop => glaze_session::main,
    glaze_files => glaze_files::main,
    glaze_media => glaze_media::main,
    glaze_notes => glaze_notes::main,
    glaze_photos => glaze_photos::main,
    glaze_settings => glaze_settings::main,
    glaze_shell => glaze_shell::main,
    glaze_studio => glaze_studio::main,
    glaze_tasks => glaze_tasks::main,
    glaze_tools => glaze_tools::main,
}
