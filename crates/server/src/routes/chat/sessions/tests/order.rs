    #[tokio::test]
    async fn the_order_route_places_chats_and_goes_back_to_time() {
        use axum::{
            Router,
            body::{Body, to_bytes},
            http::{Method, Request, StatusCode},
        };
        use tower::ServiceExt;

        let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!("../db/migrations").run(&pool).await.unwrap();
        let mut ids = Vec::new();
        for day in 1..=3 {
            let id = Uuid::new_v4();
            sqlx::query(
                "INSERT INTO chat_sessions (id, status, updated_at) VALUES (?1, 'active', ?2)",
            )
            .bind(id)
            .bind(format!("2026-01-0{day} 00:00:00"))
            .execute(&pool)
            .await
            .unwrap();
            ids.push(id);
        }
        let deployment =
            local_deployment::LocalDeployment::new_for_test_pool(db::DBService { pool })
                .await
                .unwrap();
        // The whole chat router, so "order" is not taken for a chat's id.
        let app = Router::new()
            .merge(crate::routes::chat::router(&deployment))
            .with_state(deployment);
        let send = async |method: Method, uri: &str, body: String| {
            let request = Request::builder()
                .method(method)
                .uri(uri)
                .header("content-type", "application/json")
                .body(Body::from(body))
                .unwrap();
            let response = app.clone().oneshot(request).await.unwrap();
            let status = response.status();
            let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
            (status, bytes)
        };
        let list = async || {
            let (_, bytes) = send(Method::GET, "/chat/sessions", String::new()).await;
            let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            body["data"]
                .as_array()
                .unwrap()
                .iter()
                .map(|session| session["id"].as_str().unwrap().parse::<Uuid>().unwrap())
                .collect::<Vec<_>>()
        };
        let [first, second, third] = ids[..] else {
            unreachable!()
        };
        assert_eq!(list().await, [third, second, first]);

        let order = |manual: bool| {
            serde_json::json!({ "session_ids": [second, first, third], "manual": manual })
                .to_string()
        };
        let (status, _) = send(Method::PUT, "/chat/sessions/order", order(true)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(list().await, [second, first, third]);

        let (status, _) = send(Method::PUT, "/chat/sessions/order", order(false)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(list().await, [third, second, first]);
    }
