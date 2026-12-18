// CUSTOM BRANDING: the attendant's side of the support queue (Douglas, 18/12/2026;
// plan in 6_FilaDeSuporte.md in the private repository).
//
// Only for a login the API marks "ve_fila" (currentUser), on Windows. The attendant
// turns "Disponível para a fila" on - off every time the app opens - and while it is
// on, or the Fila page is open, the app asks GET /api/fila every 15 s; the
// "disponivel" it sends is what makes the API count the attendant as available. A new
// request while available raises a Windows notification. "Atender" reserves the
// request (POST /api/fila/atender; 409 JA_ATENDIDO names who took it) and connects by
// ID as usual: a catalog machine takes its password from the address book on its own.
// The client's summary is shown as plain text, never parsed.

import 'dart:async';
import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:flutter_hbb/common.dart';
import 'package:flutter_hbb/models/platform_model.dart';
import 'package:flutter_hbb/utils/http_service.dart' as http;
import 'package:get/get.dart';

// "disponivel=1" counts for 30 s on the API (contract of 18/12/2026).
const Duration _kPoll = Duration(seconds: 15);

bool _aguardando(Map<String, dynamic> p) =>
    (p['situacao'] ?? 'aguardando') == 'aguardando';

class FilaAtendenteModel {
  /// The "Disponível para a fila" switch; starts off on every run.
  final RxBool disponivel = false.obs;

  /// The Fila page is the one showing on the home page.
  final RxBool viewOpen = false.obs;
  final RxList<Map<String, dynamic>> pedidos = <Map<String, dynamic>>[].obs;
  final RxString erro = ''.obs;

  Timer? _timer;
  bool _fetching = false;
  final Set<String> _known = {};
  bool _firstFetch = true;

  FilaAtendenteModel() {
    ever(disponivel, (_) => _update(sendOff: true));
    ever(viewOpen, (_) => _update());
    ever(gFFI.userModel.veFila, (_) => _update());
  }

  bool get enabled => isWindows && gFFI.userModel.veFila.value;

  void _update({bool sendOff = false}) {
    if (!enabled) {
      disponivel.value = false;
      viewOpen.value = false;
    }
    final polling = enabled && (disponivel.value || viewOpen.value);
    if (polling) {
      if (_timer == null) {
        _firstFetch = true;
        _timer = Timer.periodic(_kPoll, (_) => fetch());
      }
      fetch();
    } else {
      _timer?.cancel();
      _timer = null;
      pedidos.clear();
      _known.clear();
      // Tell the API at once that this login is no longer available.
      if (sendOff && enabled) fetch();
    }
  }

  Future<void> fetch() async {
    if (_fetching || !enabled) return;
    _fetching = true;
    try {
      final api = (await bind.mainGetApiServer()).trim();
      if (api.isEmpty) return;
      final url = Uri.parse('$api/api/fila').replace(queryParameters: {
        'disponivel': disponivel.value ? '1' : '0',
      });
      final resp = await http
          .get(url, headers: getHttpHeaders())
          .timeout(const Duration(seconds: 8));
      final body = jsonDecode(decode_http_response(resp));
      final List list;
      if (body is List) {
        list = body;
      } else if (body is Map && body['pedidos'] is List) {
        list = body['pedidos'];
      } else {
        erro.value = body is Map ? (body['error'] ?? 'ERRO').toString() : 'ERRO';
        return;
      }
      erro.value = '';
      if (_timer == null) return; // switched off while this was on its way
      final items = list.whereType<Map<String, dynamic>>().toList();
      _notifyNew(items);
      pedidos.assignAll(items);
    } catch (e) {
      debugPrint('support queue: $e');
      erro.value = 'SEM_CONEXAO';
    } finally {
      _fetching = false;
    }
  }

  /// The requests still waiting, which the rail's counter shows.
  int get aguardando => pedidos.where(_aguardando).length;

  void _notifyNew(List<Map<String, dynamic>> items) {
    final ids = items.map((p) => p['pedido'].toString()).toSet();
    final novos = items.where(
        (p) => _aguardando(p) && !_known.contains(p['pedido'].toString()));
    // What was already waiting when the list was first fetched is not news.
    if (!_firstFetch && disponivel.value) {
      for (final p in novos) {
        final maquina = (p['maquina'] ?? '').toString().trim();
        final id = (p['id'] ?? '').toString();
        final resumo = (p['resumo'] ?? '').toString().trim();
        final quem = maquina.isEmpty ? id : '$maquina · $id';
        bind.mainBrFilaToast(
            title: 'Novo pedido de suporte',
            text: resumo.isEmpty ? quem : '$quem\n$resumo');
      }
    }
    _firstFetch = false;
    _known
      ..clear()
      ..addAll(ids);
  }

  /// Takes the request and connects to the machine. One this login already took
  /// ("meu") only connects again.
  Future<void> atender(BuildContext context, Map<String, dynamic> p) async {
    final id = (p['id'] ?? '').toString();
    if (!_aguardando(p)) {
      if (p['meu'] == true) connect(context, id);
      return;
    }
    try {
      final api = (await bind.mainGetApiServer()).trim();
      final headers = getHttpHeaders();
      headers['Content-Type'] = 'application/json';
      final resp = await http
          .post(Uri.parse('$api/api/fila/atender'),
              headers: headers, body: jsonEncode({'pedido': p['pedido']}))
          .timeout(const Duration(seconds: 8));
      final body = jsonDecode(decode_http_response(resp));
      if (body is Map && body['error'] != null) {
        final atendente = (body['atendente'] ?? '').toString().trim();
        showToast(body['error'] == 'JA_ATENDIDO' && atendente.isNotEmpty
            ? 'Este pedido já está com $atendente.'
            : 'Não foi possível pegar este pedido.');
        fetch();
        return;
      }
    } catch (e) {
      debugPrint('support queue, take: $e');
      showToast('Não foi possível pegar este pedido.');
      return;
    }
    if (context.mounted) connect(context, id);
    fetch();
  }
}

final filaAtendente = FilaAtendenteModel();

/// Waiting time since "desde" (UTC, ISO 8601), as "8 min" or "1h05".
String _espera(dynamic desde) {
  final t = DateTime.tryParse((desde ?? '').toString());
  if (t == null) return '';
  final min = DateTime.now().toUtc().difference(t.toUtc()).inMinutes;
  if (min < 0) return '';
  if (min < 60) return '$min min';
  return '${min ~/ 60}h${(min % 60).toString().padLeft(2, '0')}';
}

class FilaAtendentePage extends StatelessWidget {
  const FilaAtendentePage({Key? key}) : super(key: key);

  @override
  Widget build(BuildContext context) {
    final divider = Theme.of(context).dividerColor.withOpacity(0.4);
    return Padding(
      padding: const EdgeInsets.fromLTRB(20, 16, 20, 12),
      child: Obx(() {
        final pedidos = filaAtendente.pedidos.toList();
        final esperando = pedidos.where(_aguardando).length;
        // Position in the queue, counting only the requests still waiting.
        var n = 0;
        final posicoes = [for (final p in pedidos) _aguardando(p) ? ++n : 0];
        return Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Row(
              children: [
                const Expanded(
                  child: Text('Fila de suporte',
                      style:
                          TextStyle(fontSize: 18, fontWeight: FontWeight.w700)),
                ),
                const Text('Disponível para a fila'),
                const SizedBox(width: 8),
                Switch(
                  value: filaAtendente.disponivel.value,
                  onChanged: (v) => filaAtendente.disponivel.value = v,
                ),
              ],
            ),
            if (filaAtendente.erro.value.isNotEmpty)
              Padding(
                padding: const EdgeInsets.only(top: 4),
                child: Text('Não foi possível ler a fila agora.',
                    style: TextStyle(color: Colors.red.shade700, fontSize: 13)),
              ),
            if (esperando > 0)
              Padding(
                padding: const EdgeInsets.only(top: 4, bottom: 10),
                child: Text('$esperando aguardando · ordem de chegada',
                    style: TextStyle(
                        fontSize: 13,
                        color: Theme.of(context)
                            .textTheme
                            .bodyMedium
                            ?.color
                            ?.withOpacity(0.7))),
              ),
            Expanded(
              child: ListView.separated(
                itemCount: pedidos.length,
                separatorBuilder: (_, __) => const SizedBox(height: 10),
                itemBuilder: (context, i) =>
                    _row(context, posicoes[i], pedidos[i], divider),
              ),
            ),
          ],
        );
      }),
    );
  }

  /// [posicao] is 0 for a request already being taken.
  Widget _row(BuildContext context, int posicao, Map<String, dynamic> p,
      Color divider) {
    final maquina = (p['maquina'] ?? '').toString().trim();
    final id = (p['id'] ?? '').toString();
    final resumo = (p['resumo'] ?? '').toString().trim();
    final online = p['online'] != false;
    final espera = _espera(p['desde']);
    final meu = p['meu'] == true;
    final atendente = (p['atendente'] ?? '').toString().trim();
    final emAtendimento = posicao == 0;
    final botao = emAtendimento && meu ? 'Conectar' : 'Atender';
    final pode = online && (!emAtendimento || meu);
    final dim =
        Theme.of(context).textTheme.bodyMedium?.color?.withOpacity(0.7);
    return Container(
      padding: const EdgeInsets.all(14),
      decoration: BoxDecoration(
        color: Theme.of(context).cardColor,
        borderRadius: BorderRadius.circular(10),
        border: Border.all(color: divider),
      ),
      child: Row(
        children: [
          SizedBox(
            width: 56,
            child: Column(
              children: [
                if (!emAtendimento)
                  Text('${posicao}º',
                      style: const TextStyle(
                          fontSize: 20, fontWeight: FontWeight.w700)),
                if (espera.isNotEmpty)
                  Text(espera,
                      style: TextStyle(
                          fontSize: 12,
                          fontWeight: FontWeight.w600,
                          color: dim)),
              ],
            ),
          ),
          const SizedBox(width: 14),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text.rich(TextSpan(children: [
                  if (maquina.isNotEmpty)
                    TextSpan(
                        text: '$maquina ',
                        style: const TextStyle(fontWeight: FontWeight.w700)),
                  TextSpan(text: maquina.isEmpty ? id : '· $id', style: TextStyle(color: dim)),
                ]), style: const TextStyle(fontSize: 14)),
                if (resumo.isNotEmpty)
                  Padding(
                    padding: const EdgeInsets.only(top: 4),
                    child: Text(resumo,
                        style: const TextStyle(fontSize: 13, height: 1.4)),
                  ),
                if (emAtendimento)
                  Padding(
                    padding: const EdgeInsets.only(top: 4),
                    child: Text(
                        meu
                            ? 'Com você'
                            : (atendente.isEmpty
                                ? 'Em atendimento'
                                : 'Com $atendente'),
                        style: TextStyle(
                            fontSize: 12,
                            fontWeight: FontWeight.w600,
                            color: dim)),
                  ),
              ],
            ),
          ),
          const SizedBox(width: 14),
          SizedBox(
            width: 110,
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                Text(online ? '● Online' : '○ Offline',
                    textAlign: TextAlign.center,
                    style: TextStyle(
                        fontSize: 12,
                        fontWeight: FontWeight.w600,
                        color: online ? Colors.green.shade700 : dim)),
                const SizedBox(height: 6),
                SizedBox(
                  height: 40,
                  child: ElevatedButton(
                    onPressed:
                        pode ? () => filaAtendente.atender(context, p) : null,
                    child: Text(botao),
                  ),
                ),
              ],
            ),
          ),
        ],
      ),
    );
  }
}
