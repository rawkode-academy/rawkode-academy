#!/usr/bin/env python3
"""
Download YouTube videos, extract audio, and upload to Cloudflare R2.
"""

import argparse
import os
import sys
import logging
import tempfile
from pathlib import Path
import subprocess
import re
from datetime import datetime, timezone
import requests
import boto3
from botocore.exceptions import NoCredentialsError, ClientError
import ffmpeg
from cuid2 import Cuid
import json
import time
from content_api import (
    D1Client,
    VIDEO_CHANNELS_DATABASE_ID,
    enqueue_transcode,
    find_video_by_youtube_id,
    get_video,
    insert_video_sql,
    invalidate_cache,
    map_youtube_channel,
    video_row,
    write_video,
)

# Create a cuid generator instance
cuid_generator = Cuid()

logging.basicConfig(
    level=logging.INFO,
    format='%(asctime)s - %(levelname)s - %(message)s'
)
logger = logging.getLogger(__name__)


class ProcessingState:
    """Manages the state of video processing to allow resumption."""
    
    STEPS = [
        'video_downloaded',
        'audio_extracted',
        'thumbnail_downloaded',
        'video_uploaded_content',
        'audio_uploaded_content',
        'thumbnail_webp_uploaded_content',
        # Named for the Cloud Run job it used to start; kept so saved state files still resume.
        'cloud_run_triggered',
        'd1_written',
        'cache_invalidated',
        'completed'
    ]

    def __init__(self, youtube_id, state_dir=None):
        self.youtube_id = youtube_id
        self.state_dir = state_dir or Path.home() / '.youtube_to_r2_state'
        self.state_dir = Path(self.state_dir)
        self.state_dir.mkdir(exist_ok=True)
        self.state_file = self.state_dir / f"{youtube_id}.json"
        self.state = self._load_state()
    
    def _load_state(self):
        """Load existing state or create new one."""
        if self.state_file.exists():
            try:
                with open(self.state_file, 'r') as f:
                    state = json.load(f)
                    logger.info(f"Loaded existing state for {self.youtube_id}")
                    return state
            except Exception as e:
                logger.warning(f"Failed to load state file: {e}. Starting fresh.")
        
        return {
            'youtube_id': self.youtube_id,
            'cuid': None,
            'video_info': {},
            'completed_steps': [],
            'artifacts': {},
            'started_at': datetime.now().isoformat(),
            'last_updated': datetime.now().isoformat()
        }
    
    def save(self):
        """Save current state to disk."""
        self.state['last_updated'] = datetime.now().isoformat()
        try:
            with open(self.state_file, 'w') as f:
                json.dump(self.state, f, indent=2)
            logger.debug(f"State saved to {self.state_file}")
        except Exception as e:
            logger.error(f"Failed to save state: {e}")
    
    def is_step_completed(self, step):
        """Check if a processing step is already completed."""
        return step in self.state['completed_steps']
    
    def mark_step_completed(self, step):
        """Mark a processing step as completed."""
        if step not in self.state['completed_steps']:
            self.state['completed_steps'].append(step)
            self.save()
            logger.info(f"Marked step '{step}' as completed")
    
    def set_cuid(self, cuid):
        """Set the CUID for this video."""
        self.state['cuid'] = cuid
        self.save()
    
    def get_cuid(self):
        """Get the CUID for this video."""
        return self.state['cuid']
    
    def set_artifact(self, key, value):
        """Store an artifact path or info."""
        self.state['artifacts'][key] = value
        self.save()
    
    def get_artifact(self, key):
        """Retrieve an artifact path or info."""
        return self.state['artifacts'].get(key)
    
    def set_video_info(self, info):
        """Store video metadata."""
        # Extract only serializable fields from yt-dlp info
        clean_info = {
            'title': info.get('title', ''),
            'description': info.get('description', ''),
            'duration': info.get('duration', 0),
            'upload_date': info.get('upload_date', ''),
            'uploader': info.get('uploader', ''),
            'view_count': info.get('view_count', 0),
            'like_count': info.get('like_count', 0),
            'thumbnails': info.get('thumbnails', []),
            'webpage_url': info.get('webpage_url', ''),
            'channel_id': info.get('channel_id', ''),
            'tags': info.get('tags', []),
            'categories': info.get('categories', []),
            'chapters': info.get('chapters', [])
        }
        self.state['video_info'] = clean_info
        self.save()
    
    def get_video_info(self):
        """Get video metadata."""
        return self.state['video_info']
    
    def cleanup(self):
        """Remove state file after successful completion."""
        if self.state_file.exists():
            self.state_file.unlink()
            logger.info(f"Cleaned up state file for {self.youtube_id}")
    
    def get_resume_info(self):
        """Get information about what will be resumed."""
        completed = self.state['completed_steps']
        remaining = [s for s in self.STEPS if s not in completed and s != 'completed']
        return {
            'completed_steps': completed,
            'remaining_steps': remaining,
            'cuid': self.state['cuid'],
            'started_at': self.state['started_at'],
            'last_updated': self.state['last_updated']
        }


class YouTubeToR2:
    def __init__(self, content_endpoint, content_access_key, content_secret_key, content_bucket):
        self.content_bucket = content_bucket

        # R2 client for content bucket
        self.content_client = boto3.client(
            's3',
            endpoint_url=content_endpoint,
            aws_access_key_id=content_access_key,
            aws_secret_access_key=content_secret_key,
            region_name='auto'
        )

    def local_video_info(self, youtube_id, video_path, d1_client, title=None, description=None):
        """
        What the importer knows about a recording the user already has: no YouTube
        call. A live stream's platform-videos row exists from when it was scheduled,
        so its title and description come from there; --title / --description cover
        a video with no row. The duration is measured from the file.
        """
        existing = get_video(d1_client, self.row_id) if d1_client else None
        title = title or (existing or {}).get('title')
        if not title:
            raise Exception(
                f"No platform-videos row exists for {youtube_id}, so there is no title. Pass --title (and optionally --description-file)."
            )
        probe = ffmpeg.probe(video_path)
        duration = int(float(probe['format'].get('duration', 0)))
        published = (existing or {}).get('publishedAt')
        upload_date = datetime.fromtimestamp(published, timezone.utc).strftime('%Y%m%d') if published else datetime.now(timezone.utc).strftime('%Y%m%d')
        return {
            'id': youtube_id,
            'title': title,
            'description': description if description is not None else (existing or {}).get('description', ''),
            'duration': duration,
            'upload_date': upload_date,
            'thumbnails': [],
        }

    def has_object(self, key):
        """Whether the content bucket already holds this key."""
        try:
            self.content_client.head_object(Bucket=self.content_bucket, Key=key)
            return True
        except ClientError as e:
            if e.response.get('Error', {}).get('Code') in ('404', 'NoSuchKey', 'NotFound'):
                return False
            raise

    def thumbnail_from_frame(self, video_path, output_dir, duration):
        """A still from 10% into the video, for a recording whose YouTube thumbnail we don't have."""
        output_path = os.path.join(output_dir, 'thumbnail.jpg')
        at = max(1, int(duration * 0.1))
        try:
            (
                ffmpeg
                .input(video_path, ss=at)
                .output(output_path, vframes=1, **{'q:v': 2})
                .overwrite_output()
                .run(capture_stdout=True, capture_stderr=True)
            )
        except ffmpeg.Error as e:
            logger.error(f"Could not take a thumbnail from the video: {e.stderr.decode()[:500] if e.stderr else e}")
            return None
        return output_path

    def fetch_metadata_only(self, youtube_id, cookies_from_browser=None):
        """Fetch YouTube video metadata without downloading the video."""
        url = f"https://www.youtube.com/watch?v={youtube_id}"

        # Check for cookies file
        cookies_file = os.path.expanduser('~/.youtube_cookies.txt')

        # Check for cookies from browser (CLI arg > env var > none)
        if cookies_from_browser is None:
            cookies_from_browser = os.environ.get('YOUTUBE_COOKIES_BROWSER', 'none')

        ydl_opts = {
            'quiet': False,
            'no_warnings': False,
            'logger': logger,
            # Don't fail if no downloadable formats are found (we only need metadata)
            'ignore_no_formats_error': True,
            # Add headers to bypass potential restrictions
            'user_agent': 'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36',
            'http_headers': {
                'User-Agent': 'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36',
                'Accept': 'text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8',
                'Accept-Language': 'en-us,en;q=0.5',
                'Sec-Fetch-Mode': 'navigate',
            },
        }

        # Add cookie authentication if available
        if cookies_from_browser and cookies_from_browser.lower() != 'none':
            ydl_opts['cookiesfrombrowser'] = (cookies_from_browser.lower(),)
            logger.info(f"Using cookies from browser: {cookies_from_browser}")
        elif os.path.exists(cookies_file):
            ydl_opts['cookiefile'] = cookies_file
            logger.info(f"Using cookies file: {cookies_file}")

        import yt_dlp  # only the download path needs it; --local-video never does
        try:
            with yt_dlp.YoutubeDL(ydl_opts) as ydl:
                logger.info(f"Fetching metadata for YouTube video: {youtube_id}")
                info = ydl.extract_info(url, download=False)
                logger.info(f"Video title: {info.get('title', 'Unknown')}")
                logger.info(f"Video duration: {info.get('duration', 0)} seconds")
                return info
        except Exception as e:
            logger.error(f"Error fetching metadata: {str(e)}")
            raise

    def download_video(self, youtube_id, output_dir, max_retries=3, cookies_from_browser=None):
        """Download YouTube video in highest quality with retry logic."""
        import yt_dlp  # only the download path needs it; --local-video never does
        url = f"https://www.youtube.com/watch?v={youtube_id}"

        # Check for cookies file
        cookies_file = os.path.expanduser('~/.youtube_cookies.txt')

        # Check for PO token (for mobile web client)
        po_token = os.environ.get('YOUTUBE_PO_TOKEN')

        # Check for cookies from browser (CLI arg > env var > none)
        if cookies_from_browser is None:
            cookies_from_browser = os.environ.get('YOUTUBE_COOKIES_BROWSER', 'none')

        ydl_opts = {
            # Remove explicit format selection to let yt-dlp auto-select like CLI
            # This should match the default CLI behavior
            'outtmpl': os.path.join(output_dir, '%(id)s.%(ext)s'),
            'merge_output_format': 'mkv',  # Merge to MKV to ensure compatibility
            'quiet': False,
            'no_warnings': False,
            'verbose': True,  # Enable verbose mode for debugging
            'logger': logger,
            'progress_hooks': [self._download_hook],  # Add progress hook
            'retries': 10,  # Number of retries for network errors
            'fragment_retries': 10,  # Retry failed fragments
            'skip_unavailable_fragments': False,  # Don't skip fragments
            'http_chunk_size': 10485760,  # 10MB chunks
            'continuedl': True,  # Continue partial downloads
            # Add headers to bypass 403 errors
            'user_agent': 'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36',
            'http_headers': {
                'User-Agent': 'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36',
                'Accept': 'text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8',
                'Accept-Language': 'en-us,en;q=0.5',
                'Sec-Fetch-Mode': 'navigate',
            },
            'extractor_args': {
                'youtube': {
                    'player_client': ['tv_embedded+tv+web'],  # TV embedded works best currently
                    'player_skip': [],  # Don't skip any player configs
                }
            },
            'nocheckcertificate': True,  # Skip certificate verification if needed
            'prefer_insecure': True,  # Use HTTP if HTTPS fails
        }

        # Add PO token if provided for mobile web client
        if po_token:
            ydl_opts['extractor_args']['youtube']['po_token'] = f'mweb.gvs+{po_token}'
            logger.info("Using PO token for mobile web client")

        # Add cookies from browser or file (try to match CLI behavior - no cookies by default)
        cookies_set = False
        if cookies_from_browser and cookies_from_browser.lower() != 'none':
            # Only add cookies if explicitly requested
            try:
                ydl_opts['cookiesfrombrowser'] = (cookies_from_browser,)
                logger.info(f"Using cookies from browser: {cookies_from_browser}")
                cookies_set = True
            except Exception as e:
                logger.warning(f"Failed to use cookies from browser {cookies_from_browser}: {e}")
                logger.info("Falling back to cookies file or PO token")
        elif os.path.exists(cookies_file):
            ydl_opts['cookiefile'] = cookies_file
            logger.info(f"Using cookies from {cookies_file}")
            cookies_set = True
        else:
            logger.info("No cookies set - using default CLI behavior")
            logger.info("  Enable cookies if needed:")
            logger.info("  1. Set YOUTUBE_COOKIES_BROWSER environment variable (chrome/firefox/safari/edge)")
            logger.info("  2. OR export cookies to ~/.youtube_cookies.txt")
            logger.info("  3. OR set YOUTUBE_PO_TOKEN environment variable (see https://github.com/yt-dlp/yt-dlp/wiki/PO-Token-Guide)")

        for attempt in range(max_retries):
            try:
                logger.info(f"Download attempt {attempt + 1} of {max_retries}")

                with yt_dlp.YoutubeDL(ydl_opts) as ydl:
                    logger.info(f"Downloading video: {youtube_id}")
                    logger.info(f"URL: {url}")
                    logger.info(f"Output directory: {output_dir}")

                    # First extract info without downloading to check availability
                    logger.info("Extracting video info...")
                    info = ydl.extract_info(url, download=False)
                    logger.info(f"Video title: {info.get('title', 'Unknown')}")
                    logger.info(f"Video duration: {info.get('duration', 0)} seconds")

                    # Log available video formats with resolution
                    formats = info.get('formats', [])
                    logger.info(f"Available formats: {len(formats)}")

                    # Find and log the best video formats
                    video_formats = [f for f in formats if f.get('vcodec') != 'none' and f.get('height')]
                    video_formats.sort(key=lambda x: (x.get('height', 0), x.get('fps', 0)), reverse=True)

                    if video_formats:
                        logger.info("Top video formats available:")
                        for fmt in video_formats[:5]:  # Show top 5
                            height = fmt.get('height', 'N/A')
                            fps = fmt.get('fps', 'N/A')
                            vcodec = fmt.get('vcodec', 'N/A')
                            format_id = fmt.get('format_id', 'N/A')
                            ext = fmt.get('ext', 'N/A')
                            logger.info(f"  Format {format_id}: {height}p @ {fps}fps, codec={vcodec}, ext={ext}")

                    # Log what yt-dlp will actually download
                    logger.info(f"Selected format: {info.get('format', 'Unknown')}")
                    logger.info(f"Selected resolution: {info.get('height', 'Unknown')}p")

                    # Now download
                    logger.info("Starting actual download...")
                    info = ydl.extract_info(url, download=True)

                    # Detect the actual downloaded file
                    detected_file, file_ext = self.detect_video_file(youtube_id, output_dir)

                    if not detected_file:
                        # Fallback to yt-dlp's prepared filename
                        filename = ydl.prepare_filename(info)
                        if not os.path.exists(filename):
                            raise Exception(f"No video file found for {youtube_id}")
                    else:
                        filename = detected_file
                        logger.info(f"Detected video file: {filename} (format: {file_ext})")

                    # Verify file exists and has content
                    if os.path.exists(filename):
                        file_size = os.path.getsize(filename)
                        logger.info(f"Downloaded file: {filename} (size: {file_size} bytes)")
                        if file_size == 0:
                            raise Exception("Downloaded file is empty")
                    else:
                        raise Exception(f"Downloaded file not found: {filename}")

                    # Convert to mkv for transcode compatibility (handles any format)
                    filename = self.ensure_mkv_format(filename, output_dir)

                    return filename, info

            except Exception as e:
                logger.error(f"Error on attempt {attempt + 1}: {str(e)}")

                if attempt < max_retries - 1:
                    wait_time = (attempt + 1) * 5  # Exponential backoff
                    logger.info(f"Waiting {wait_time} seconds before retry...")
                    time.sleep(wait_time)

                    # Clean up any partial downloads
                    for file in os.listdir(output_dir):
                        if file.startswith(youtube_id) and file.endswith('.part'):
                            partial_file = os.path.join(output_dir, file)
                            logger.info(f"Removing partial file: {partial_file}")
                            os.remove(partial_file)
                else:
                    logger.error(f"Failed after {max_retries} attempts")
                    import traceback
                    logger.error(f"Traceback: {traceback.format_exc()}")
                    raise

    def _download_hook(self, d):
        """Hook to monitor download progress."""
        if d['status'] == 'downloading':
            percent = d.get('_percent_str', 'N/A')
            speed = d.get('_speed_str', 'N/A')
            logger.debug(f"Downloading: {percent} at {speed}")
        elif d['status'] == 'finished':
            logger.info(f"Download finished: {d.get('filename', 'unknown')}")

    def detect_video_file(self, youtube_id, output_dir):
        """Detect the actual video file downloaded by yt-dlp.

        Returns:
            tuple: (filepath, extension) or (None, None) if not found
        """
        # Common video extensions in order of likelihood
        video_extensions = ['.mp4', '.webm', '.mkv', '.mov', '.avi', '.flv', '.m4v', '.3gp', '.wmv']

        # First, try exact ID match with known extensions
        for ext in video_extensions:
            filepath = os.path.join(output_dir, f"{youtube_id}{ext}")
            if os.path.exists(filepath):
                file_size = os.path.getsize(filepath)
                if file_size > 0:
                    logger.info(f"Found video file: {filepath} (size: {file_size} bytes)")
                    return filepath, ext

        # Fallback: search for any file starting with youtube_id
        # This handles cases where yt-dlp adds format codes or other suffixes
        for file in os.listdir(output_dir):
            if file.startswith(youtube_id) and not file.endswith('.part'):
                filepath = os.path.join(output_dir, file)
                if os.path.isfile(filepath):
                    file_size = os.path.getsize(filepath)
                    if file_size > 0:
                        _, ext = os.path.splitext(file)
                        logger.info(f"Found video file via pattern match: {filepath} (size: {file_size} bytes)")
                        return filepath, ext

        logger.warning(f"No video file found for {youtube_id} in {output_dir}")
        return None, None

    def ensure_mkv_format(self, video_path, output_dir):
        """Ensure video is in MKV format, converting if necessary.

        Args:
            video_path: Path to the input video file
            output_dir: Directory for output file

        Returns:
            str: Path to MKV file (either original if already MKV, or converted)
        """
        # If already MKV, return as-is
        if video_path.endswith('.mkv'):
            logger.info("Video is already in MKV format")
            return video_path

        # Determine output path
        base_name = os.path.splitext(os.path.basename(video_path))[0]
        mkv_path = os.path.join(output_dir, f"{base_name}.mkv")

        source_format = os.path.splitext(video_path)[1].lstrip('.')
        logger.info(f"Converting {source_format.upper()} to MKV for transcode compatibility...")

        input_stream = ffmpeg.input(video_path)

        # Try conversion with all streams first
        try:
            logger.debug("Attempting conversion with all streams...")
            (
                ffmpeg
                .output(input_stream, mkv_path, vcodec='copy', acodec='copy', scodec='copy')
                .overwrite_output()
                .run(capture_stdout=True, capture_stderr=True)
            )
        except ffmpeg.Error as e:
            logger.warning(f"Full stream conversion failed: {e.stderr.decode()[:500] if e.stderr else 'Unknown error'}")
            logger.info("Trying conversion without subtitles (mov_text not supported in MKV)...")

            # Fallback: exclude subtitles which often have incompatible codecs
            try:
                (
                    ffmpeg
                    .output(input_stream, mkv_path, vcodec='copy', acodec='copy', sn=None)
                    .overwrite_output()
                    .run(capture_stdout=True, capture_stderr=True)
                )
            except ffmpeg.Error as e2:
                error_msg = e2.stderr.decode() if e2.stderr else 'Unknown error'
                logger.error(f"Conversion without subtitles also failed: {error_msg}")
                raise Exception(f"Failed to convert {source_format} to MKV: {error_msg}")

        # Verify the output file exists and has content
        if os.path.exists(mkv_path):
            output_size = os.path.getsize(mkv_path)
            input_size = os.path.getsize(video_path)

            if output_size == 0:
                raise Exception(f"Converted MKV file is empty")

            logger.info(f"Successfully converted to MKV: {mkv_path}")
            logger.info(f"Size change: {input_size} bytes -> {output_size} bytes")

            # Remove the original file to save space
            try:
                os.remove(video_path)
                logger.info(f"Removed original {source_format} file")
            except Exception as e:
                logger.warning(f"Could not remove original file: {e}")

            return mkv_path
        else:
            raise Exception(f"MKV output file was not created")

    def extract_audio(self, video_path, output_dir):
        """Extract audio from video as MP3."""
        output_path = os.path.join(output_dir, 'audio.mp3')
        logger.info(f"Extracting audio to MP3")

        try:
            (
                ffmpeg
                .input(video_path)
                .output(output_path, vn=None, acodec='mp3', audio_bitrate='192k')
                .overwrite_output()
                .run(capture_stdout=True, capture_stderr=True)
            )
            logger.info(f"Audio extracted to: {output_path}")
            return output_path
        except ffmpeg.Error as e:
            error_msg = e.stderr.decode() if e.stderr else 'Unknown error'
            logger.error(f"FFmpeg error: {error_msg}")
            raise Exception(f"Audio extraction failed: {error_msg}")

    def download_thumbnail(self, video_info, output_dir):
        """Download the best quality thumbnail as a temporary conversion source."""
        thumbnails = video_info.get('thumbnails', [])
        if not thumbnails:
            logger.warning("No thumbnails found")
            return None

        # Sort by quality (prefer higher resolution)
        thumbnails.sort(key=lambda x: x.get('width', 0) * x.get('height', 0), reverse=True)
        best_thumbnail = thumbnails[0]

        thumbnail_url = best_thumbnail['url']
        thumbnail_path = os.path.join(output_dir, 'thumbnail.jpg')

        try:
            logger.info(f"Downloading thumbnail: {thumbnail_url}")
            response = requests.get(thumbnail_url, stream=True)
            response.raise_for_status()

            with open(thumbnail_path, 'wb') as f:
                for chunk in response.iter_content(chunk_size=8192):
                    f.write(chunk)

            logger.info(f"Thumbnail saved to: {thumbnail_path}")
            return thumbnail_path

        except Exception as e:
            logger.error(f"Error downloading thumbnail: {str(e)}")
            return None

    def convert_thumbnail_to_webp(self, thumbnail_path, output_dir):
        """Convert thumbnail to WebP for the website CDN URL convention."""
        output_path = os.path.join(output_dir, 'thumbnail.webp')
        logger.info("Converting thumbnail to WebP")

        try:
            subprocess.run(
                [
                    'ffmpeg',
                    '-y',
                    '-i', thumbnail_path,
                    '-c:v', 'libwebp',
                    '-q:v', '85',
                    output_path,
                ],
                check=True,
                capture_output=True,
                text=True,
            )
            logger.info(f"WebP thumbnail saved to: {output_path}")
            return output_path
        except subprocess.CalledProcessError as e:
            error_msg = e.stderr or str(e)
            logger.error(f"Thumbnail WebP conversion failed: {error_msg}")
            raise Exception(f"Thumbnail WebP conversion failed: {error_msg}")

    def upload_to_r2(self, local_path, bucket, r2_key, content_type='application/octet-stream'):
        """Upload file to Cloudflare R2."""
        try:
            logger.info(f"Uploading to R2 bucket '{bucket}': {r2_key}")

            with open(local_path, 'rb') as file:
                self.content_client.upload_fileobj(
                    file,
                    bucket,
                    r2_key,
                    ExtraArgs={'ContentType': content_type}
                )

            logger.info(f"Successfully uploaded to {bucket}: {r2_key}")
            return True

        except NoCredentialsError:
            logger.error("R2 credentials not available")
            raise
        except ClientError as e:
            logger.error(f"Client error uploading to R2: {str(e)}")
            raise
        except Exception as e:
            logger.error(f"Error uploading to R2: {str(e)}")
            raise

    def trigger_transcode_job(self, video_cuid):
        """Queue the transcode (platform/video-processing, a Cloudflare Container). Returns its job id."""
        logger.info(f"Queueing transcode job for {video_cuid}")
        return enqueue_transcode(video_cuid)

    def build_video_row(self, cuid, video_info):
        """The platform-videos row; description_doc is the TipTap document."""
        # upload_date is YYYYMMDD (UTC); publishedAt is Unix seconds
        upload_date = video_info.get('upload_date', '')
        try:
            published_at = datetime.strptime(upload_date, '%Y%m%d').replace(tzinfo=timezone.utc)
        except (TypeError, ValueError):
            published_at = datetime.now(timezone.utc)

        return video_row(
            cuid,
            video_info.get('title', ''),
            video_info.get('description', ''),
            video_info.get('duration', 0),
            published_at,
        )

    def process_video(self, youtube_id, resume=True, skip_cloud_run=False, force_cloud_run=False, local_video_path=None, cookies_from_browser=None, d1_client=None, channels_client=None, title=None, description=None):
        """Download video, extract audio, and upload all assets."""
        # Initialize state management
        state = ProcessingState(youtube_id)
        
        # Check if we're resuming
        if resume and state.get_cuid():
            video_cuid = state.get_cuid()
            resume_info = state.get_resume_info()
            logger.info(f"Resuming processing for {youtube_id} (CUID: {video_cuid})")
            logger.info(f"Completed steps: {', '.join(resume_info['completed_steps'])}")
            logger.info(f"Remaining steps: {', '.join(resume_info['remaining_steps'])}")
        else:
            # A live stream already has a row from when it was scheduled; the
            # recording belongs to that row, not a new one.
            existing = find_video_by_youtube_id(channels_client, youtube_id) if channels_client else None
            if existing:
                video_cuid = existing
                logger.info(f"Using existing platform-videos row {video_cuid} for {youtube_id}")
            else:
                video_cuid = str(cuid_generator.generate())
                logger.info(f"Generated CUID: {video_cuid}")
            state.set_cuid(video_cuid)
        self.row_id = video_cuid

        with tempfile.TemporaryDirectory() as temp_dir:
            try:
                # Handle video acquisition (download from YouTube or use local file)
                if not state.is_step_completed('video_downloaded'):
                    if local_video_path:
                        # Use local video file
                        logger.info(f"Using local video file: {local_video_path}")
                        if not os.path.exists(local_video_path):
                            raise FileNotFoundError(f"Local video file not found: {local_video_path}")

                        # No YouTube call: the scheduled row and the file itself say what this is
                        video_info = self.local_video_info(youtube_id, local_video_path, d1_client, title, description)

                        # Copy local file to temp directory and ensure MKV format
                        import shutil
                        temp_video_path = os.path.join(temp_dir, os.path.basename(local_video_path))
                        shutil.copy2(local_video_path, temp_video_path)
                        video_path = self.ensure_mkv_format(temp_video_path, temp_dir)

                        state.set_artifact('video_path', video_path)
                        state.set_video_info(video_info)
                        state.mark_step_completed('video_downloaded')
                        logger.info(f"Successfully prepared local video: {video_path}")
                    else:
                        # Download from YouTube
                        video_path, video_info = self.download_video(youtube_id, temp_dir, cookies_from_browser=cookies_from_browser)
                        state.set_artifact('video_path', video_path)
                        state.set_video_info(video_info)  # This now extracts only serializable data
                        state.mark_step_completed('video_downloaded')
                else:
                    logger.info("Skipping video download - already completed")
                    video_info = state.get_video_info()
                    # Re-download or re-copy to temp dir for processing if needed
                    if not state.is_step_completed('audio_extracted') or not state.is_step_completed('video_uploaded_content'):
                        if local_video_path:
                            # Re-copy local file
                            import shutil
                            temp_video_path = os.path.join(temp_dir, os.path.basename(local_video_path))
                            shutil.copy2(local_video_path, temp_video_path)
                            video_path = self.ensure_mkv_format(temp_video_path, temp_dir)
                        else:
                            video_path, _ = self.download_video(youtube_id, temp_dir, cookies_from_browser=cookies_from_browser)

                # Extract audio
                if not state.is_step_completed('audio_extracted'):
                    audio_path = self.extract_audio(video_path, temp_dir)
                    state.set_artifact('audio_path', audio_path)
                    state.mark_step_completed('audio_extracted')
                else:
                    logger.info("Skipping audio extraction - already completed")
                    audio_path = os.path.join(temp_dir, 'audio.mp3')
                    # Re-extract if needed for upload
                    if not state.is_step_completed('audio_uploaded_content') and state.is_step_completed('video_downloaded'):
                        audio_path = self.extract_audio(video_path, temp_dir)

                # Download thumbnail
                if not state.is_step_completed('thumbnail_downloaded'):
                    if local_video_path and not video_info.get('thumbnails'):
                        # A recording has no YouTube thumbnail to fetch; keep one already uploaded (the scheduled
                        # stream's), otherwise take a frame.
                        if self.has_object(f"videos/{video_cuid}/thumbnail.webp"):
                            logger.info("thumbnail.webp already exists in the content bucket; keeping it")
                            thumbnail_path = None
                            state.mark_step_completed('thumbnail_downloaded')
                            state.mark_step_completed('thumbnail_webp_uploaded_content')
                        else:
                            thumbnail_path = self.thumbnail_from_frame(video_path, temp_dir, video_info.get('duration', 0))
                            if thumbnail_path:
                                state.mark_step_completed('thumbnail_downloaded')
                    else:
                        thumbnail_path = self.download_thumbnail(video_info, temp_dir)
                        if thumbnail_path:
                            state.set_artifact('thumbnail_path', thumbnail_path)
                            state.mark_step_completed('thumbnail_downloaded')
                else:
                    logger.info("Skipping thumbnail download - already completed")
                    thumbnail_path = None
                    # Re-download if needed for upload
                    if not state.is_step_completed('thumbnail_webp_uploaded_content'):
                        thumbnail_path = self.download_thumbnail(video_info, temp_dir)

                # Upload video to CONTENT bucket
                if not state.is_step_completed('video_uploaded_content'):
                    # Video should always be mkv at this point (converted if necessary)
                    self.upload_to_r2(
                        video_path,
                        self.content_bucket,
                        f"videos/{video_cuid}/original.mkv",
                        'video/x-matroska'
                    )
                    state.mark_step_completed('video_uploaded_content')
                else:
                    logger.info("Skipping video upload to content bucket - already completed")

                # Upload audio to CONTENT bucket
                if not state.is_step_completed('audio_uploaded_content'):
                    self.upload_to_r2(
                        audio_path,
                        self.content_bucket,
                        f"videos/{video_cuid}/original.mp3",
                        'audio/mpeg'
                    )
                    state.mark_step_completed('audio_uploaded_content')
                else:
                    logger.info("Skipping audio upload to content bucket - already completed")

                # Upload thumbnail to CONTENT bucket if it exists. The website expects
                # thumbnail.webp; the downloaded JPEG is only a temporary source.
                if thumbnail_path:
                    if not state.is_step_completed('thumbnail_webp_uploaded_content'):
                        thumbnail_webp_path = self.convert_thumbnail_to_webp(thumbnail_path, temp_dir)
                        self.upload_to_r2(
                            thumbnail_webp_path,
                            self.content_bucket,
                            f"videos/{video_cuid}/thumbnail.webp",
                            'image/webp'
                        )
                        state.mark_step_completed('thumbnail_webp_uploaded_content')
                    else:
                        logger.info("Skipping WebP thumbnail upload to content bucket - already completed")

                # Trigger transcode job
                if skip_cloud_run and not force_cloud_run:
                    logger.info("Skipping transcode job trigger as requested")
                    operation_name = None
                elif not state.is_step_completed('cloud_run_triggered') or force_cloud_run:
                    if state.is_step_completed('cloud_run_triggered') and force_cloud_run:
                        logger.info("Forcing transcode job trigger (already completed previously)")
                    operation_name = self.trigger_transcode_job(video_cuid)
                    state.set_artifact('cloud_run_operation', operation_name)
                    state.set_artifact('cloud_run_triggered_at', datetime.now().isoformat())
                    state.mark_step_completed('cloud_run_triggered')
                else:
                    previous_trigger = state.get_artifact('cloud_run_triggered_at')
                    logger.info(f"transcode job already triggered at {previous_trigger}")
                    logger.info("Use --force-transcode to trigger again or --skip-transcode to skip")
                    operation_name = state.get_artifact('cloud_run_operation')

                # Create the platform-videos row, then tell the website
                row = self.build_video_row(video_cuid, video_info)
                sql_insert = insert_video_sql(row)
                if d1_client is None:
                    logger.info("Skipping D1 write as requested; apply the SQL below yourself")
                elif not state.is_step_completed('d1_written'):
                    write_video(d1_client, row)
                    state.mark_step_completed('d1_written')
                else:
                    logger.info("Skipping D1 write - already completed")

                if channels_client is not None and state.is_step_completed('d1_written'):
                    map_youtube_channel(channels_client, video_cuid, youtube_id)

                if d1_client is not None and state.is_step_completed('d1_written') and not state.is_step_completed('cache_invalidated'):
                    if invalidate_cache([f"videos:{video_cuid}"]):
                        state.mark_step_completed('cache_invalidated')

                # Mark as completed
                state.mark_step_completed('completed')

                logger.info(f"Successfully processed video {youtube_id}")

                return {
                    'youtube_id': youtube_id,
                    'cuid': video_cuid,
                    'title': video_info.get('title', 'Unknown'),
                    'content_paths': {
                        'video': f"videos/{video_cuid}/original.mkv",
                        'audio': f"videos/{video_cuid}/original.mp3",
                        'thumbnail': f"videos/{video_cuid}/thumbnail.webp"
                    },
                    'cloud_run_operation': operation_name if not skip_cloud_run else None,
                    'sql_insert': sql_insert,
                    'd1_written': state.is_step_completed('d1_written'),
                    'cache_invalidated': state.is_step_completed('cache_invalidated'),
                    'video_info': {
                        'duration': video_info.get('duration', 0),
                        'upload_date': video_info.get('upload_date', ''),
                        'description': video_info.get('description', '')
                    }
                }

            except Exception as e:
                logger.error(f"Failed to process video {youtube_id}: {str(e)}")
                raise


def main():
    parser = argparse.ArgumentParser(description='Download YouTube video and upload to Cloudflare R2')
    parser.add_argument('youtube_id', help='YouTube video ID', nargs='?')
    parser.add_argument('--no-resume', action='store_true', help='Start fresh, ignoring any saved state')
    parser.add_argument('--cleanup-state', action='store_true', help='Remove saved state for this video')
    parser.add_argument('--show-state', action='store_true', help='Show current state and exit')
    parser.add_argument('--skip-transcode', '--skip-transcode', action='store_true', help='Skip transcode job trigger even if not completed')
    parser.add_argument('--force-transcode', '--force-transcode', action='store_true', help='Force transcode job trigger even if already completed')
    parser.add_argument('--skip-d1', action='store_true',
                        help='Do not create the platform-videos row (or invalidate the website cache); only print the SQL')
    parser.add_argument('--title', help='Title for a --local-video import that has no platform-videos row yet')
    parser.add_argument('--description-file', help='Plain-text description for a --local-video import that has no row yet')
    parser.add_argument('--local-video', help='Path to local video file (skip YouTube download, fetch metadata only)')
    parser.add_argument('--cookies-from-browser', choices=['chrome', 'firefox', 'safari', 'edge', 'opera', 'brave', 'chromium', 'vivaldi'],
                        help='Browser to extract cookies from (overrides YOUTUBE_COOKIES_BROWSER env var)')

    # Handle the special case where YouTube ID starts with hyphen
    args, remaining = parser.parse_known_args()
    
    # If youtube_id is None and we have remaining args, it's likely a YouTube ID starting with hyphen
    if args.youtube_id is None and remaining:
        args.youtube_id = remaining[0]
    elif args.youtube_id is None:
        parser.error("the following arguments are required: youtube_id")
    
    # Handle state management commands
    if args.show_state:
        state = ProcessingState(args.youtube_id)
        if state.get_cuid():
            resume_info = state.get_resume_info()
            print(f"\nState for YouTube ID: {args.youtube_id}")
            print(f"CUID: {resume_info['cuid']}")
            print(f"Started: {resume_info['started_at']}")
            print(f"Last Updated: {resume_info['last_updated']}")
            print(f"\nCompleted Steps:")
            for step in resume_info['completed_steps']:
                print(f"  ✓ {step}")
                if step == 'cloud_run_triggered':
                    triggered_at = state.get_artifact('cloud_run_triggered_at')
                    if triggered_at:
                        print(f"     (triggered at: {triggered_at})")
            print(f"\nRemaining Steps:")
            for step in resume_info['remaining_steps']:
                print(f"  ○ {step}")
            
            # Show transcode artifacts if available
            operation = state.get_artifact('cloud_run_operation')
            if operation:
                print(f"\ntranscode Operation: {operation}")
        else:
            print(f"No saved state found for YouTube ID: {args.youtube_id}")
        sys.exit(0)
    
    if args.cleanup_state:
        state = ProcessingState(args.youtube_id)
        state.cleanup()
        print(f"Cleaned up state for YouTube ID: {args.youtube_id}")
        sys.exit(0)

    # Get required environment variables
    content_endpoint = os.environ.get('CONTENT_ENDPOINT')
    content_access_key = os.environ.get('CONTENT_ACCESS_KEY')
    content_secret_key = os.environ.get('CONTENT_SECRET_KEY')
    content_bucket = os.environ.get('CONTENT_BUCKET')

    # Validate required environment variables
    missing_vars = []
    if not content_endpoint:
        missing_vars.append('CONTENT_ENDPOINT')
    if not content_access_key:
        missing_vars.append('CONTENT_ACCESS_KEY')
    if not content_secret_key:
        missing_vars.append('CONTENT_SECRET_KEY')
    if not content_bucket:
        missing_vars.append('CONTENT_BUCKET')

    # D1 (platform-videos) credentials, unless only printing the SQL
    d1_client = None
    channels_client = None
    if not args.skip_d1:
        d1_client = D1Client.from_env()
        channels_client = D1Client.from_env(VIDEO_CHANNELS_DATABASE_ID)
        if d1_client is None:
            missing_vars.extend(v for v in ('CLOUDFLARE_ACCOUNT_ID', 'CLOUDFLARE_API_TOKEN') if not os.environ.get(v))
        if not os.environ.get('CACHE_INVALIDATION_TOKEN'):
            logger.warning("CACHE_INVALIDATION_TOKEN is not set; the website cache will not be invalidated after the D1 write")

    if missing_vars:
        logger.error(f"Missing required environment variables: {', '.join(missing_vars)}")
        logger.error("Run with `cuenv exec -e production -- ...` (see env.cue), or pass --skip-d1 to only print the SQL")
        sys.exit(1)

    try:
        processor = YouTubeToR2(
            content_endpoint,
            content_access_key,
            content_secret_key,
            content_bucket
        )

        result = processor.process_video(
            args.youtube_id,
            resume=not args.no_resume,
            skip_cloud_run=args.skip_transcode,
            force_cloud_run=args.force_transcode,
            local_video_path=args.local_video,
            cookies_from_browser=args.cookies_from_browser,
            d1_client=d1_client,
            channels_client=channels_client,
            title=args.title,
            description=Path(args.description_file).read_text() if args.description_file else None
        )

        print(f"\nSuccess!")
        print(f"Video: {result['title']}")
        print(f"CUID: {result['cuid']}")
        print(f"Duration: {result['video_info']['duration']} seconds")
        print(f"\nContent Bucket Uploads:")
        print(f"  Video: {result['content_paths']['video']}")
        print(f"  Audio: {result['content_paths']['audio']}")
        print(f"  Thumbnail: {result['content_paths']['thumbnail']}")
        if result.get('cloud_run_operation'):
            print(f"\ntranscode Job:")
            print(f"  Operation: {result['cloud_run_operation']}")
            state = ProcessingState(args.youtube_id)
            triggered_at = state.get_artifact('cloud_run_triggered_at')
            if triggered_at:
                print(f"  Triggered at: {triggered_at}")
        print(f"\nplatform-videos row: {'written' if result['d1_written'] else 'NOT written'}")
        print(f"Website cache: {'invalidated' if result['cache_invalidated'] else 'NOT invalidated'}")
        print(f"\n{'='*80}")
        print("SQL INSERT STATEMENT (platform-videos):")
        print("="*80)
        print(result['sql_insert'])
        print("="*80)
        
        # State file is now preserved after completion for reference

    except Exception as e:
        logger.error(f"Failed: {str(e)}")
        sys.exit(1)


if __name__ == '__main__':
    main()
