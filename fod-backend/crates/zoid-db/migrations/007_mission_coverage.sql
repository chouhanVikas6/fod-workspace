CREATE TABLE IF NOT EXISTS mission_coverage (
    mission_id BIGINT PRIMARY KEY REFERENCES missions(id) ON DELETE CASCADE,
    coverage_geojson TEXT NOT NULL DEFAULT 'null',
    covered_area_sq_m DOUBLE PRECISION NOT NULL DEFAULT 0,
    processed_frames BIGINT NOT NULL DEFAULT 0,
    origin_lat DOUBLE PRECISION,
    origin_lon DOUBLE PRECISION,
    cell_size_m DOUBLE PRECISION NOT NULL DEFAULT 0.5,
    cells_json TEXT NOT NULL DEFAULT '[]',
    last_updated_ms BIGINT NOT NULL DEFAULT 0,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS coverage_frame_footprints (
    mission_id BIGINT NOT NULL REFERENCES missions(id) ON DELETE CASCADE,
    frame_id TEXT NOT NULL,
    cam_id TEXT,
    captured_at_ms BIGINT NOT NULL,
    PRIMARY KEY (mission_id, frame_id)
);

CREATE INDEX IF NOT EXISTS coverage_frame_footprints_mission_idx
    ON coverage_frame_footprints (mission_id, captured_at_ms);
