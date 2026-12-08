-- Transcoding moved from Cloud Run to platform/video-processing. The column
-- held a Cloud Run execution name; it now holds the video-processing job id.
ALTER TABLE studio_recording_ingest_events
  RENAME COLUMN cloud_run_execution TO job_reference;

ALTER TABLE studio_recording_vod_claims
  RENAME COLUMN cloud_run_execution TO job_reference;
