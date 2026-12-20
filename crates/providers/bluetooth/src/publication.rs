// SPDX-License-Identifier: MPL-2.0

use super::{Error, Result, transport};
use std::time::Duration;
use tokio::time::{sleep, timeout};

/// One local registration, without discovery, pairing or a callback listener.
/// The two outcomes are sustained local visibility and verified removal.
pub async fn check_local_mns() -> Result<(bool, bool)> {
    let session = bluer::Session::new().await.map_err(|_| Error)?;
    let [ref name] = session.adapter_names().await.map_err(|_| Error)?[..] else {
        return Err(Error);
    };
    let adapter = session.adapter(name).map_err(|_| Error)?;
    check(
        || async {
            if !adapter.is_powered().await.map_err(|_| Error)? {
                return Err(Error);
            }
            let ids = adapter.uuids().await.map_err(|_| Error)?.ok_or(Error)?;
            Ok(ids.contains(&transport::MNS_UUID))
        },
        transport::register(&session),
    )
    .await
}

async fn check<H, F: Future<Output = Result<bool>>>(
    read: impl Fn() -> F,
    register: impl Future<Output = Result<H>>,
) -> Result<(bool, bool)> {
    if read().await? {
        return Err(Error);
    }
    let profile = register.await?;
    let wait = async |expected| {
        timeout(Duration::from_secs(5), async {
            while read().await? != expected {
                sleep(Duration::from_millis(100)).await;
            }
            Ok::<_, Error>(())
        })
        .await
        .map_err(|_| Error)?
    };
    let visible = async {
        wait(true).await?;
        for _ in 0..10 {
            sleep(Duration::from_secs(1)).await;
            if !read().await? {
                return Err(Error);
            }
        }
        Ok(())
    }
    .await;
    drop(profile);
    let removed = wait(false).await;
    Ok((visible.is_ok(), removed.is_ok()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[tokio::test(start_paused = true)]
    async fn local_mns_visibility_and_cleanup() {
        let active = Cell::new(false);
        struct Lease<'a>(&'a Cell<bool>);
        impl Drop for Lease<'_> {
            fn drop(&mut self) {
                self.0.set(false);
            }
        }
        let register = || async {
            assert!(!active.replace(true));
            Ok(Lease(&active))
        };
        let read = || std::future::ready(Ok(active.get()));
        assert_eq!(check(read, register()).await, Ok((true, true)));
        assert!(!active.get());
        assert_eq!(
            check(|| async { Ok(false) }, register()).await,
            Ok((false, true))
        );
        assert!(!active.get());
        let seen = Cell::new(false);
        assert_eq!(
            check(
                || async {
                    seen.set(seen.get() || active.get());
                    Ok(seen.get())
                },
                register()
            )
            .await,
            Ok((true, false))
        );
        active.set(true);
        assert!(check(read, register()).await.is_err());
    }
}
