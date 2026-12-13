import 'dart:convert';

import 'package:http/http.dart' as http;

String scriptText(String quote, {bool two = false}) => jsonEncode({
  'turns': [
    {
      'speaker': 'A',
      'source': 1,
      'evidence': quote,
      'text': 'Here are the highlights.',
    },
    if (two)
      {'speaker': 'B', 'source': 1, 'evidence': quote, 'text': 'What changed?'},
  ],
});

http.Response scriptResponse(http.Request request, {bool two = false}) {
  final contents = (jsonDecode(request.body) as Map)['contents'] as List;
  final parts = (contents.single as Map)['parts'] as List;
  final input = (parts.single as Map)['text'] as String;
  final articles = (jsonDecode(input) as Map)['articles'] as List;
  final first = articles.first as String;
  return http.Response(
    jsonEncode({
      'candidates': [
        {
          'finishReason': 'STOP',
          'content': {
            'parts': [
              {'text': scriptText(first.substring(0, 7), two: two)},
            ],
          },
        },
      ],
    }),
    200,
    headers: {'content-type': 'application/json; charset=utf-8'},
  );
}

http.Response availableVoices(http.Request request) => http.Response(
  jsonEncode({
    'voices': [
      for (final id in request.url.queryParametersAll['voice_ids']!)
        {'voice_id': id},
    ],
  }),
  200,
);
