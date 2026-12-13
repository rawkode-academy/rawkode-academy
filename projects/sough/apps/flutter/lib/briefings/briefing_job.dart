import 'briefing_files.dart';
import 'genfm.dart';

enum BriefingPhase { scripting, speaking, generating, downloading }

// Not a Studio project ID. Persist a local marker BEFORE either paid call.
// A crash, timeout or ambiguous response must never cause an automatic retry.
bool isDialogue(String? id) => id?.startsWith('dialogue_') ?? false;

/// Shared by the phone and short-lived Android Auto engine. The caller holds
/// the app-wide lease and is responsible for obtaining the appropriate consent.
Future<void> runBriefingJob({
  required BriefingFiles files,
  required ElevenLabs api,
  required Gemini? gemini,
  required String? pending,
  required BriefingSource? source,
  required Hosts hosts,
  required String instructions,
  required bool fromCar,
  required bool Function() cancelled,
  required void Function(BriefingPhase) progress,
}) async {
  final project = pending;
  if (isDialogue(project)) {
    throw const BriefingError(
      'An earlier request may have incurred charges. Check both providers before clearing it.',
    );
  }
  if (project == null) {
    final id = 'dialogue_${DateTime.now().microsecondsSinceEpoch}';
    if (cancelled()) return;
    await files.remember(id, fromCar: fromCar);
    if (cancelled()) return;
    progress(BriefingPhase.scripting);
    final script = await gemini!.write(source!, hosts, instructions);
    if (cancelled()) return;
    if (fromCar && !await BriefingFiles.autoEnabled()) {
      throw const BriefingError(
        'Car generation disabled.',
        carStatus: 'disabled',
      );
    }
    progress(BriefingPhase.speaking);
    await files.download(id, api.speak(script));
    return;
  }
  if (cancelled()) return;
  progress(BriefingPhase.generating);
  for (var attempt = 0; attempt < 60; attempt++) {
    if (cancelled()) return;
    final snapshot = await api.snapshot(project);
    if (cancelled()) return;
    if (snapshot != null) {
      progress(BriefingPhase.downloading);
      await files.download(project, api.audio(project, snapshot));
      return;
    }
    await Future<void>.delayed(const Duration(seconds: 10));
  }
  throw const BriefingError(
    'Still waiting for Studio. Resume later without generating again.',
  );
}
