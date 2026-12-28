use anyhow::{Result, anyhow};
use reqwest::multipart;
use serde::Deserialize;
use sha2::{Sha256, Digest};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Deserialize)]
pub struct CloudinaryUploadResponse {
    pub public_id: String,
    pub secure_url: String,
    pub url: String,
    pub format: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

pub struct Cloudinary {
    cloud_name: String,
    api_key: String,
    api_secret: String,
}

impl Cloudinary {
    pub fn new(cloud_name: &str, api_key: &str, api_secret: &str) -> Self {
        Self {
            cloud_name: cloud_name.to_string(),
            api_key: api_key.to_string(),
            api_secret: api_secret.to_string(),
        }
    }

    pub fn is_configured(&self) -> bool {
        !self.cloud_name.is_empty() && !self.api_key.is_empty() && !self.api_secret.is_empty()
    }

    fn generate_signature(&self, params: &str) -> String {
        let to_sign = format!("{}{}", params, self.api_secret);
        let mut hasher = Sha256::new();
        hasher.update(to_sign.as_bytes());
        format!("{:x}", hasher.finalize())
    }

    pub async fn upload_image(&self, file_bytes: Vec<u8>, folder: &str) -> Result<CloudinaryUploadResponse> {
        if !self.is_configured() {
            return Err(anyhow!("Cloudinary is not configured"));
        }

        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)?
            .as_secs();

        let params = format!("folder={}&timestamp={}", folder, timestamp);
        let signature = self.generate_signature(&params);

        let client = reqwest::Client::new();
        let form = multipart::Form::new()
            .text("api_key", self.api_key.clone())
            .text("timestamp", timestamp.to_string())
            .text("signature", signature)
            .text("folder", folder.to_string())
            .part("file", multipart::Part::bytes(file_bytes).file_name("image.jpg"));

        let url = format!(
            "https://api.cloudinary.com/v1_1/{}/image/upload",
            self.cloud_name
        );

        let response = client
            .post(&url)
            .multipart(form)
            .send()
            .await?
            .json::<CloudinaryUploadResponse>()
            .await?;

        Ok(response)
    }
}
