#[derive(Debug, Clone)]
pub struct DriverConfig {
    pub car_backend_url: String,
}

impl DriverConfig {
    pub fn load() -> Self {
        let car_backend_url = std::env::var("CAR_BACKEND_URL")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .or_else(|| {
                std::env::var("NEXT_PUBLIC_SERVER_URL")
                    .ok()
                    .filter(|v| !v.trim().is_empty())
            })
            .unwrap_or_else(|| "http://127.0.0.1:50051".to_string());

        Self { car_backend_url }
    }
}
