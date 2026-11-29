use axum::Router;
use reqwest::Url;
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

pub struct Server {
    base: Url,
    task: JoinHandle<()>,
}

impl Server {
    pub async fn start(router: Router) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
        let task = tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });
        Self { base, task }
    }

    pub fn url(&self, path: &str) -> Url {
        let url = self.base.join(path).unwrap();
        assert_eq!(url.origin(), self.base.origin());
        url
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
    }
}
