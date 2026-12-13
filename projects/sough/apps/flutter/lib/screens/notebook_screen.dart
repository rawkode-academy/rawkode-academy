import 'package:flutter/services.dart';
import 'package:http/http.dart' as http;
import 'package:material_ui/material_ui.dart';

import '../bridge/sough_bridge.dart';
import '../notebook/export.dart';

class NotebookScreen extends StatefulWidget {
  const NotebookScreen({super.key, required this.bridge});

  final SoughBridge bridge;

  @override
  State<NotebookScreen> createState() => _NotebookScreenState();
}

class _NotebookScreenState extends State<NotebookScreen> {
  late final Future<String> preview = unreadSnapshot(widget.bridge);
  bool busy = false;
  String? message;
  String? link;

  Future<void> upload(String text) async {
    if (busy || link != null) return;
    setState(() {
      busy = true;
      message = 'Waiting for Google…';
    });
    final client = http.Client();
    final export = NotebookExport(client, notebookProject);
    try {
      final token = await const MethodChannel('sough/notebook').invokeMethod<String>('authorise');
      if (!mounted) return;
      if (token == null || token.isEmpty) {
        message = 'Google access cancelled or unavailable. Nothing uploaded.';
        return;
      }
      setState(() => message = 'Uploading…');
      await export.upload(text, token);
      message = 'Source submitted. Google may still be processing it.';
    } catch (_) {
      message = export.link == null
          ? 'Export could not be confirmed. Check Google access and NotebookLM before retrying.'
          : 'Notebook created. Check NotebookLM to see if the source arrived.';
    } finally {
      client.close();
      if (mounted) {
        setState(() {
          busy = false;
          link = export.link;
        });
      }
    }
  }

  @override
  Widget build(BuildContext context) => PopScope(
    canPop: !busy,
    child: Scaffold(
      appBar: AppBar(title: const Text('Gemini Notebook')),
      body: FutureBuilder<String>(
        future: preview,
        builder: (context, snapshot) {
          if (snapshot.hasError) return const Center(child: Text('Could not load unread articles.'));
          final text = snapshot.data;
          if (text == null) return const Center(child: CircularProgressIndicator());
          if (text.isEmpty) return const Center(child: Text('No unread articles fit this export.'));
          return SafeArea(
            child: Padding(
              padding: const EdgeInsets.all(16),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  Expanded(
                    child: SingleChildScrollView(
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          const Text(
                            'Review before sharing with Google. Upload creates a new “Sough unread articles” notebook with one text source. Personal Google accounts only.',
                          ),
                          const SizedBox(height: 12),
                          const Text(
                            'Across all feeds • from the first 50 unread articles • up to 900 KB (larger articles skipped) • summaries when full text is unavailable',
                          ),
                          const Divider(),
                          Text(text),
                        ],
                      ),
                    ),
                  ),
                  if (message != null) Text(message!),
                  if (notebookProject.isEmpty)
                    const Text(
                      'Preview only. Google OAuth and a quota project must be configured for this build.',
                    )
                  else if (link != null)
                    FilledButton(
                      onPressed: () => widget.bridge.openExternalUrl(link!),
                      child: const Text('Open in NotebookLM'),
                    )
                  else
                    FilledButton(
                      onPressed: busy ? null : () => upload(text),
                      child: const Text('Upload to Google'),
                    ),
                ],
              ),
            ),
          );
        },
      ),
    ),
  );
}
