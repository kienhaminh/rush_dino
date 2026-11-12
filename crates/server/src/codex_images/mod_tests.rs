use super::{scratch_in_for_tests, with_scratch_in_for_tests};

#[tokio::test]
async fn scratch_override_is_scoped_to_the_polled_future() {
    let first = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    let first_path = first.path().to_owned();
    let second_path = second.path().to_owned();

    assert_eq!(scratch_in_for_tests(), None);
    tokio::join!(
        with_scratch_in_for_tests(first_path.clone(), async {
            tokio::task::yield_now().await;
            assert_eq!(scratch_in_for_tests(), Some(first_path.clone()));
            with_scratch_in_for_tests(second_path.clone(), async {
                tokio::task::yield_now().await;
                assert_eq!(scratch_in_for_tests(), Some(second_path.clone()));
            })
            .await;
            assert_eq!(scratch_in_for_tests(), Some(first_path.clone()));
            tokio::spawn(async {
                assert_eq!(scratch_in_for_tests(), None);
            })
            .await
            .unwrap();
        }),
        with_scratch_in_for_tests(second_path.clone(), async {
            tokio::task::yield_now().await;
            assert_eq!(scratch_in_for_tests(), Some(second_path.clone()));
        }),
        async {
            tokio::task::yield_now().await;
            assert_eq!(scratch_in_for_tests(), None);
        },
    );
    assert_eq!(scratch_in_for_tests(), None);
}
