import 'package:flutter/widgets.dart';
import 'package:http/http.dart' as http;

import '../bridge/method_channel_bridge.dart';
import '../bridge/models.dart';
import '../state/sough_controller.dart';
import 'briefing_files.dart';
import 'briefing_job.dart';
import 'genfm.dart';

/// This engine has no activity, playback channel or account lifecycle. Its
/// native handler exposes only the two library reads and private job storage.
class _CarReader extends MethodChannelSoughBridge {
  @override
  Stream<PlaybackState> get playbackStream => const Stream.empty();
}

/// No automatic startup, retry, or playback. Android calls this entry point
/// only from an authorised, explicit media item command.
Future<void> startCarBriefing() async {
  WidgetsFlutterBinding.ensureInitialized();
  final client = http.Client();
  final controller = SoughController(bridge: _CarReader());
  var result = 'failed';
  try {
    result = await generateFromCar(controller, client);
  } on BriefingError catch (e) {
    result = e.carStatus;
  } catch (_) {
    // Never forward exception strings, keys or source material to a car.
  } finally {
    client.close();
    controller.dispose();
    controller.bridge.dispose();
    await BriefingFiles.channel.invokeMethod<void>(
      'finishAutoBriefing',
      result,
    );
  }
}

Future<String> generateFromCar(
  SoughController controller,
  http.Client client,
) async {
  if (!await BriefingFiles.autoEnabled()) return 'disabled';
  final files = await BriefingFiles.open();
  final pending = await files.pending();
  if (pending != null && (isDialogue(pending) || !files.isAutoPending())) {
    return 'phone';
  }
  BriefingSource? source;
  if (pending == null) {
    try {
      source = await BriefingSource.collect(controller, null);
    } on BriefingError catch (e) {
      return e.carStatus;
    }
  }
  // Native code checks the key and parked opt-in again before decrypting.
  final key = await BriefingFiles.readKey();
  final gemini = pending == null
      ? Gemini(client, await BriefingFiles.readGeminiKey())
      : null;
  await runBriefingJob(
    files: files,
    api: ElevenLabs(client, key),
    voices: pending == null
        ? await BriefingFiles.voices()
        : const BriefingVoices(),
    gemini: gemini,
    pending: pending,
    source: source,
    hosts: Hosts.one,
    instructions: '',
    fromCar: true,
    cancelled: () => false,
    progress: (_) {},
  );
  return 'ready';
}
