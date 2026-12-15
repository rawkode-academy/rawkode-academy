"""Tests for the --local-video path: no YouTube call, metadata from the scheduled row and the file. Run: python -I -m unittest discover -s . -p 'test_*.py'"""

import os
import subprocess
import tempfile
import unittest
from unittest import mock

import youtube_to_r2
from botocore.exceptions import ClientError
from youtube_to_r2 import YouTubeToR2


def make_video(path, seconds=4):
    subprocess.run(
        ["ffmpeg", "-y", "-loglevel", "error", "-f", "lavfi", "-i", f"testsrc=duration={seconds}:size=320x240:rate=10",
         "-f", "lavfi", "-i", f"sine=duration={seconds}", "-shortest", "-c:v", "libx264", "-c:a", "aac", path],
        check=True,
    )


def importer():
    with mock.patch("boto3.client"):
        return YouTubeToR2("https://r2.invalid", "k", "s", "bucket")


class LocalVideoTest(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.addCleanup(self.dir.cleanup)
        self.video = os.path.join(self.dir.name, "stream.mp4")
        make_video(self.video)

    def test_info_comes_from_the_scheduled_row_and_the_file(self):
        i = importer()
        i.row_id = "scheduled"
        row = {"id": "scheduled", "title": "Live show", "description": "About it", "publishedAt": 1765000000}
        with mock.patch.object(youtube_to_r2, "get_video", return_value=row), mock.patch.object(i, "fetch_metadata_only", side_effect=AssertionError("must not call YouTube")):
            info = i.local_video_info("abcdefghijk", self.video, object())
        self.assertEqual(info["title"], "Live show")
        self.assertEqual(info["description"], "About it")
        self.assertEqual(info["duration"], 4)
        self.assertEqual(info["upload_date"], "20251206")
        self.assertEqual(info["thumbnails"], [])

    def test_a_new_video_needs_a_title(self):
        i = importer()
        i.row_id = "new"
        with mock.patch.object(youtube_to_r2, "get_video", return_value=None):
            with self.assertRaisesRegex(Exception, "Pass --title"):
                i.local_video_info("abcdefghijk", self.video, object())
            info = i.local_video_info("abcdefghijk", self.video, object(), title="Given", description="D")
        self.assertEqual((info["title"], info["description"]), ("Given", "D"))

    def test_thumbnail_is_a_frame(self):
        path = importer().thumbnail_from_frame(self.video, self.dir.name, 4)
        self.assertTrue(path and os.path.getsize(path) > 0)

    def test_has_object(self):
        i = importer()
        i.content_client.head_object.return_value = {}
        self.assertTrue(i.has_object("k"))
        i.content_client.head_object.side_effect = ClientError({"Error": {"Code": "404"}}, "HeadObject")
        self.assertFalse(i.has_object("k"))
        i.content_client.head_object.side_effect = ClientError({"Error": {"Code": "403"}}, "HeadObject")
        with self.assertRaises(ClientError):
            i.has_object("k")

    def test_whole_run_without_youtube(self):
        """process_video end to end with R2, D1 and the queue faked: uploads three objects, queues the transcode, maps the id."""
        i = importer()
        i.content_client.head_object.side_effect = ClientError({"Error": {"Code": "404"}}, "HeadObject")
        row = {"id": "scheduled", "title": "Live show", "description": "About", "publishedAt": 1765000000}
        calls = []
        with tempfile.TemporaryDirectory() as state_dir, \
                mock.patch.object(youtube_to_r2, "get_video", return_value=row), \
                mock.patch.object(youtube_to_r2, "find_video_by_youtube_id", return_value="scheduled"), \
                mock.patch.object(youtube_to_r2, "write_video", side_effect=lambda c, r: calls.append(("write", r["id"]))), \
                mock.patch.object(youtube_to_r2, "map_youtube_channel", side_effect=lambda c, v, y: calls.append(("map", v, y))), \
                mock.patch.object(youtube_to_r2, "enqueue_transcode", side_effect=lambda v: calls.append(("transcode", v)) or "job1"), \
                mock.patch.object(youtube_to_r2, "invalidate_cache", return_value=True), \
                mock.patch.object(youtube_to_r2, "ProcessingState", lambda y: _RealState(y, state_dir)), \
                mock.patch.object(i, "fetch_metadata_only", side_effect=AssertionError("must not call YouTube")):
            result = i.process_video("abcdefghijk", local_video_path=self.video, d1_client=object(), channels_client=object())
        keys = sorted(c.args[2] for c in i.content_client.upload_fileobj.call_args_list)
        self.assertEqual(keys, ["videos/scheduled/original.mkv", "videos/scheduled/original.mp3", "videos/scheduled/thumbnail.webp"])
        self.assertIn(("transcode", "scheduled"), calls)
        self.assertIn(("map", "scheduled", "abcdefghijk"), calls)
        self.assertEqual(result["video_info"]["duration"], 4)


_RealState = youtube_to_r2.ProcessingState


if __name__ == "__main__":
    unittest.main()
