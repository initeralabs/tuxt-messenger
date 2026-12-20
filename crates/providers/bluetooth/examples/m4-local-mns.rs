// SPDX-License-Identifier: MPL-2.0
use std::process::ExitCode;

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    if std::env::var_os("CI").is_some() || std::env::args().skip(1).ne(["--live"]) {
        return ExitCode::from(2);
    }
    match tuxt_bluetooth::check_local_mns().await {
        Ok((visible, removed)) => {
            println!("baseline=absent registered=true visible_10s={visible} cleanup={removed}");
            ExitCode::from(u8::from(!visible || !removed))
        }
        Err(_) => {
            println!("local_mns=preflight_or_registration_incomplete");
            ExitCode::from(2)
        }
    }
}
