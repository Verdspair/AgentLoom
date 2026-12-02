#[cfg(feature = "embed-webui")]
use axum::http::header;
use axum::http::{StatusCode, Uri};
use axum::response::{IntoResponse, Response};

#[cfg(feature = "embed-webui")]
#[derive(rust_embed::RustEmbed)]
#[folder = "../../apps/web-console/dist"]
struct EmbeddedAssets;

pub fn is_available() -> bool {
    #[cfg(feature = "embed-webui")]
    {
        EmbeddedAssets::get("index.html").is_some()
    }
    #[cfg(not(feature = "embed-webui"))]
    {
        false
    }
}

pub async fn serve_embedded(uri: Uri) -> Response {
    #[cfg(feature = "embed-webui")]
    {
        let raw_path = uri.path().trim_start_matches('/');
        if raw_path.starts_with("api/") {
            return StatusCode::NOT_FOUND.into_response();
        }
        let target = if raw_path.is_empty() {
            "index.html"
        } else {
            raw_path
        };
        if let Some(file) = EmbeddedAssets::get(target) {
            let mime = mime_guess::from_path(target).first_or_octet_stream();
            return (
                [(header::CONTENT_TYPE, mime.as_ref().to_string())],
                file.data,
            )
                .into_response();
        }
        if let Some(index) = EmbeddedAssets::get("index.html") {
            return (
                [(header::CONTENT_TYPE, "text/html; charset=utf-8".to_string())],
                index.data,
            )
                .into_response();
        }
        StatusCode::NOT_FOUND.into_response()
    }
    #[cfg(not(feature = "embed-webui"))]
    {
        let _ = uri;
        StatusCode::NOT_FOUND.into_response()
    }
}
