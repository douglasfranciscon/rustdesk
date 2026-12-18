// CUSTOM BRANDING: "Pedir suporte", the client's side of the support queue (Douglas,
// 18/12/2026; plan in 6_FilaDeSuporte.md in the private repository).
//
// Brand builds on Windows only. The service holds the request and talks to the API
// (src/hbbs_http/fila.rs); this window asks it for the state every few seconds, which
// is also how the service knows the window is still open. Closing the window with a
// request open asks first, and takes the client out of the queue ("desistente").
// Every text the API or the client wrote is shown as plain text.

import 'dart:async';
import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:flutter_hbb/brand.dart';
import 'package:flutter_hbb/common.dart';
import 'package:flutter_hbb/models/platform_model.dart';

const int kFilaMaxResumo = 250;
const Duration _kPoll = Duration(seconds: 3);

bool get filaClienteEnabled => isWindows && kBrandFolder.isNotEmpty;

Map<String, dynamic> _parse(String s) {
  try {
    final v = jsonDecode(s);
    if (v is Map<String, dynamic>) return v;
  } catch (_) {}
  return {};
}

/// The request while it is waiting or being taken; null otherwise.
Map<String, dynamic>? _openPedido(Map<String, dynamic> state) {
  final p = state['pedido'];
  if (p is! Map<String, dynamic>) return null;
  final situacao = p['situacao'];
  return situacao == 'aguardando' || situacao == 'em_atendimento' ? p : null;
}

/// Called before the main window closes: false keeps it open. With a request open it
/// asks, and a "yes" takes the client out of the queue.
Future<bool> filaConfirmClose() async {
  if (!filaClienteEnabled) return true;
  final state = _parse(await bind.mainBrFilaState());
  if (_openPedido(state) == null) return true;
  final sair = await gFFI.dialogManager.show<bool>((setState, close, context) {
    return CustomAlertDialog(
      title: const Text('Sair da fila?'),
      content: const Text('Se fechar, você sai da fila e o pedido é cancelado.'),
      actions: [
        dialogButton('Fechar mesmo assim',
            onPressed: () => close(true), isOutline: true),
        dialogButton('Continuar na fila', onPressed: () => close(false)),
      ],
      onSubmit: () => close(false),
      onCancel: () => close(false),
    );
  });
  if (sair != true) return false;
  await bind.mainBrFilaCancelar(motivo: 'fechou');
  return true;
}

class FilaCliente extends StatefulWidget {
  const FilaCliente({Key? key}) : super(key: key);

  @override
  State<FilaCliente> createState() => _FilaClienteState();
}

class _FilaClienteState extends State<FilaCliente> {
  Map<String, dynamic> _state = {};
  Timer? _timer;
  bool _sending = false;

  // The logged-out window is short (800-high laptops at 150% leave no room to
  // grow it), so the card sits below the fold under the ID and password. Each
  // time a different card shows up, the page scrolls to bring it into view.
  final GlobalKey _cardKey = GlobalKey();
  String _shownCard = '';

  void _revealCard(String kind) {
    if (kind == _shownCard) return;
    _shownCard = kind;
    if (kind.isEmpty) return;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      final ctx = _cardKey.currentContext;
      if (ctx == null) return;
      Scrollable.ensureVisible(ctx,
          alignment: 1.0, duration: const Duration(milliseconds: 250));
    });
  }

  @override
  void initState() {
    super.initState();
    if (!filaClienteEnabled) return;
    _poll();
    _timer = Timer.periodic(_kPoll, (_) => _poll());
  }

  @override
  void dispose() {
    _timer?.cancel();
    super.dispose();
  }

  Future<void> _poll() async {
    final s = await bind.mainBrFilaState();
    if (!mounted || _sending) return;
    setState(() => _state = _parse(s));
  }

  void _apply(String s) {
    if (!mounted) return;
    final state = _parse(s);
    setState(() {
      _sending = false;
      if (state.isNotEmpty) {
        _state = state;
      } else {
        _state = {..._state, 'erro': 'SEM_CONEXAO'};
      }
    });
  }

  Future<void> _pedir() async {
    final controller = TextEditingController();
    final resumo = await gFFI.dialogManager.show<String>((setState, close, context) {
      submit() => close(controller.text);
      return CustomAlertDialog(
        title: const Text('Pedir suporte'),
        content: SizedBox(
          width: 420,
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              const Text(
                  'Conte em poucas palavras o que está acontecendo. O atendente lê isso antes de conectar.'),
              const SizedBox(height: 12),
              TextField(
                controller: controller,
                autofocus: true,
                maxLength: kFilaMaxResumo,
                maxLines: 4,
                minLines: 3,
                decoration: const InputDecoration(
                  labelText: 'Resumo',
                  border: OutlineInputBorder(),
                ),
              ),
            ],
          ),
        ),
        actions: [
          dialogButton('Cancelar', onPressed: () => close(null), isOutline: true),
          dialogButton('Enviar pedido', onPressed: submit),
        ],
        onSubmit: submit,
        onCancel: () => close(null),
      );
    });
    if (resumo == null) return;
    setState(() => _sending = true);
    _apply(await bind.mainBrFilaPedir(resumo: resumo));
  }

  Future<void> _cancelar() async {
    setState(() => _sending = true);
    _apply(await bind.mainBrFilaCancelar(motivo: 'cancelou'));
  }

  @override
  Widget build(BuildContext context) {
    if (!filaClienteEnabled) return const SizedBox.shrink();
    final pedido = _openPedido(_state);
    _revealCard(pedido == null
        ? ''
        : '${pedido['situacao']}/${pedido['disponivel']}');
    if (pedido != null) return _card(context, pedido);
    if (_state['ativa'] != true) return const SizedBox.shrink();
    final erro = (_state['erro'] ?? '').toString();
    return Padding(
      padding: const EdgeInsets.fromLTRB(20, 8, 20, 8),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          SizedBox(
            height: 48,
            child: ElevatedButton.icon(
              onPressed: _sending ? null : _pedir,
              icon: const Icon(Icons.support_agent),
              label: const Text('Pedir suporte',
                  style: TextStyle(fontSize: 16, fontWeight: FontWeight.w600)),
            ),
          ),
          if (erro.isNotEmpty)
            Padding(
              padding: const EdgeInsets.only(top: 8),
              child: Text(
                'Não foi possível pedir suporte agora. Tente de novo em instantes.',
                style: TextStyle(color: Colors.red.shade700, fontSize: 13),
              ),
            ),
        ],
      ),
    );
  }

  Widget _card(BuildContext context, Map<String, dynamic> pedido) {
    final situacao = pedido['situacao'];
    final posicao = pedido['posicao'];
    final atendente = (pedido['atendente'] ?? '').toString().trim();
    final List<Widget> children;
    final Color border;
    final Color fill;
    final isDark = Theme.of(context).brightness == Brightness.dark;
    if (situacao == 'em_atendimento') {
      border = Colors.green.shade600;
      fill = isDark ? Colors.green.withOpacity(0.12) : Colors.green.shade50;
      children = [
        _title(
            Icon(Icons.check_circle_outline,
                color: Colors.green.shade700, size: 24),
            atendente.isEmpty
                ? 'Um atendente vai te atender'
                : '$atendente vai te atender'),
        const SizedBox(height: 4),
        const Text('A conexão chega em instantes.'),
      ];
    } else if (pedido['disponivel'] == false) {
      border = Colors.orange.shade700;
      fill = isDark ? Colors.orange.withOpacity(0.12) : Colors.orange.shade50;
      children = [
        _title(Icon(Icons.schedule, color: Colors.orange.shade800, size: 24),
            'Nenhum atendente disponível agora'),
        const SizedBox(height: 4),
        const Text(
            'Seu pedido ficou na fila e será atendido assim que alguém entrar.'),
        if (posicao is num) ...[
          const SizedBox(height: 6),
          Text('Posição na fila: ${posicao.toInt()}º'),
        ],
        const SizedBox(height: 12),
        _cancelButton(),
      ];
    } else {
      border = MyTheme.accent;
      fill = Theme.of(context).cardColor;
      children = [
        const Text('Você está na fila',
            style: TextStyle(fontSize: 16, fontWeight: FontWeight.w700)),
        if (posicao is num)
          Text('${posicao.toInt()}º',
              style: TextStyle(
                  fontSize: 44,
                  fontWeight: FontWeight.w700,
                  color: MyTheme.accent,
                  height: 1.2)),
        const SizedBox(height: 12),
        _cancelButton(),
      ];
    }
    return Container(
      key: _cardKey,
      margin: const EdgeInsets.fromLTRB(20, 8, 20, 8),
      padding: const EdgeInsets.all(16),
      decoration: BoxDecoration(
        color: fill,
        borderRadius: BorderRadius.circular(12),
        border: Border.all(color: border, width: 2),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: children,
      ),
    );
  }

  /// The icon beside the title, not above it, to keep the card short.
  Widget _title(Widget icon, String text) => Row(
        children: [
          icon,
          const SizedBox(width: 10),
          Expanded(
            child: Text(text,
                style:
                    const TextStyle(fontSize: 16, fontWeight: FontWeight.w700)),
          ),
        ],
      );

  Widget _cancelButton() => SizedBox(
        width: double.infinity,
        height: 44,
        child: OutlinedButton(
          onPressed: _sending ? null : _cancelar,
          child: const Text('Cancelar pedido'),
        ),
      );
}
