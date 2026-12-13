import 'briefing_files.dart';
import 'genfm.dart';

enum BriefingPhase { creating, generating, downloading }

/// Shared by the phone and short-lived Android Auto engine. The caller holds
/// the app-wide lease and is responsible for obtaining the appropriate consent.
Future<void> runBriefingJob({
  required BriefingFiles files,
  required GenFm api,
  required String? pending,
  required BriefingSource? source,
  required Hosts hosts,
  required String instructions,
  required bool fromCar,
  required bool Function() cancelled,
  required void Function(BriefingPhase) progress,
}) async {
  var project = pending;
  if (project == null) {
    progress(BriefingPhase.creating);
    project = await api.create(source!, hosts, instructions);
    await files.remember(project, fromCar: fromCar);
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
