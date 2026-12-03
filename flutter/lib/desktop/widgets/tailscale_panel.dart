import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:provider/provider.dart';

import '../../common.dart';
import '../../models/tailscale_model.dart';

class TailscalePanel extends StatefulWidget {
  final TailscaleModel model;
  final ValueChanged<String>? onFillTarget;

  const TailscalePanel({
    Key? key,
    required this.model,
    this.onFillTarget,
  }) : super(key: key);

  @override
  State<TailscalePanel> createState() => _TailscalePanelState();
}

class _TailscalePanelState extends State<TailscalePanel> {
  late final TextEditingController _searchController;

  @override
  void initState() {
    super.initState();
    _searchController = TextEditingController(text: widget.model.searchQuery);
  }

  @override
  void dispose() {
    _searchController.dispose();
    super.dispose();
  }

  void _copyText(String value) {
    if (value.isEmpty) return;
    Clipboard.setData(ClipboardData(text: value));
    showToast(translate('Copied'));
  }

  @override
  Widget build(BuildContext context) {
    return ChangeNotifierProvider<TailscaleModel>.value(
      value: widget.model,
      child: Consumer<TailscaleModel>(
        builder: (context, model, _) {
          final snapshot = model.snapshot;
          final filteredPeers = model.filteredPeers;
          return Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              _buildStatusBanner(context, model, snapshot),
              const SizedBox(height: 10),
              _buildFilterToolbar(
                  context, model, snapshot, filteredPeers.length),
              const SizedBox(height: 10),
              Expanded(
                child: _buildBody(context, model, snapshot, filteredPeers),
              ),
            ],
          );
        },
      ),
    );
  }

  Widget _buildStatusBanner(
    BuildContext context,
    TailscaleModel model,
    TailscaleSnapshot snapshot,
  ) {
    final isDark = Theme.of(context).brightness == Brightness.dark;
    final theme = Theme.of(context);
    final extBorder = MyTheme.color(context).border3 ?? theme.dividerColor;
    final running = snapshot.isRunning;
    final hardened = model.isTailscaleOnlyMode;
    final selfNode = snapshot.selfNode;
    final selfIp = selfNode?.primaryIp ?? '';

    final Color stateColor;
    if (running) {
      stateColor = const Color(0xFF16A34A);
    } else if (snapshot.available) {
      stateColor = const Color(0xFFD97706);
    } else {
      stateColor = isDark ? Colors.grey.shade400 : Colors.grey.shade600;
    }

    final bannerBg =
        isDark ? const Color(0xFF1F222A) : const Color(0xFFF6F8FC);

    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 12),
      decoration: BoxDecoration(
        color: bannerBg,
        borderRadius: BorderRadius.circular(10),
        border: Border.all(color: extBorder),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              Container(
                width: 9,
                height: 9,
                decoration: BoxDecoration(
                  color: stateColor,
                  shape: BoxShape.circle,
                ),
              ),
              const SizedBox(width: 8),
              Text(
                'Tailscale ${snapshot.backendState}',
                style: theme.textTheme.titleSmall?.copyWith(
                  fontWeight: FontWeight.w600,
                ),
              ),
              const SizedBox(width: 8),
              _buildPillBadge(
                context: context,
                icon: hardened
                    ? Icons.verified_user_rounded
                    : Icons.shield_outlined,
                label: hardened ? 'Tailscale-Only Hardened' : 'Standard Mode',
                foreground: hardened
                    ? (isDark
                        ? const Color(0xFF4ADE80)
                        : const Color(0xFF15803D))
                    : (theme.textTheme.bodySmall?.color ?? Colors.grey),
                background: hardened
                    ? (isDark
                        ? const Color(0xFF14532D).withOpacity(0.45)
                        : const Color(0xFFDCFCE7))
                    : theme.colorScheme.background,
                tooltip: hardened
                    ? 'Public discovery & non-Tailscale direct sockets are blocked'
                    : 'Tailscale discovery active',
              ),
              const Spacer(),
              if (selfIp.isNotEmpty)
                Tooltip(
                  message: 'Copy local Tailscale IP',
                  child: InkWell(
                    borderRadius: BorderRadius.circular(6),
                    onTap: () => _copyText(selfIp),
                    child: Container(
                      padding: const EdgeInsets.symmetric(
                          horizontal: 8, vertical: 4),
                      decoration: BoxDecoration(
                        color: theme.scaffoldBackgroundColor,
                        borderRadius: BorderRadius.circular(6),
                        border: Border.all(color: extBorder),
                      ),
                      child: Row(
                        mainAxisSize: MainAxisSize.min,
                        children: [
                          const Icon(
                            Icons.copy_rounded,
                            size: 13,
                            color: MyTheme.accent,
                          ),
                          const SizedBox(width: 5),
                          Text(
                            selfIp,
                            style: theme.textTheme.bodySmall?.copyWith(
                              fontFamily: 'monospace',
                              fontWeight: FontWeight.w600,
                            ),
                          ),
                        ],
                      ),
                    ),
                  ),
                ),
              const SizedBox(width: 6),
              Tooltip(
                message: translate('Refresh'),
                child: SizedBox(
                  width: 30,
                  height: 30,
                  child: IconButton(
                    padding: EdgeInsets.zero,
                    iconSize: 18,
                    onPressed: model.isLoading ? null : () => model.refresh(),
                    icon: model.isLoading
                        ? const SizedBox(
                            width: 15,
                            height: 15,
                            child: CircularProgressIndicator(strokeWidth: 2),
                          )
                        : const Icon(Icons.refresh_rounded),
                  ),
                ),
              ),
            ],
          ),
          if (selfNode != null || snapshot.directBindAddrs.isNotEmpty) ...[
            const SizedBox(height: 8),
            Wrap(
              spacing: 8,
              runSpacing: 6,
              crossAxisAlignment: WrapCrossAlignment.center,
              children: [
                if (selfNode != null && selfNode.displayName.isNotEmpty)
                  Text(
                    'Host: ${selfNode.displayName}',
                    style: theme.textTheme.bodySmall?.copyWith(
                      color:
                          theme.textTheme.bodySmall?.color?.withOpacity(0.8),
                    ),
                  ),
                if (snapshot.directBindAddrs.isNotEmpty)
                  ...snapshot.directBindAddrs.map(
                    (addr) => Tooltip(
                      message:
                          'Direct listener bound exclusively to Tailscale address (zero public exposure)',
                      child: Container(
                        padding: const EdgeInsets.symmetric(
                            horizontal: 7, vertical: 2),
                        decoration: BoxDecoration(
                          color: theme.scaffoldBackgroundColor,
                          borderRadius: BorderRadius.circular(5),
                          border: Border.all(color: extBorder),
                        ),
                        child: Row(
                          mainAxisSize: MainAxisSize.min,
                          children: [
                            Icon(
                              Icons.lock_outline_rounded,
                              size: 12,
                              color: isDark
                                  ? const Color(0xFF4ADE80)
                                  : const Color(0xFF15803D),
                            ),
                            const SizedBox(width: 4),
                            Text(
                              'Listen $addr',
                              style: theme.textTheme.bodySmall?.copyWith(
                                fontSize: 11,
                                fontFamily: 'monospace',
                              ),
                            ),
                          ],
                        ),
                      ),
                    ),
                  )
                else if (hardened)
                  Text(
                    'Bound strictly to Tailscale interface (zero public port exposure)',
                    style: theme.textTheme.bodySmall?.copyWith(
                      fontSize: 11,
                      color:
                          theme.textTheme.bodySmall?.color?.withOpacity(0.75),
                    ),
                  ),
              ],
            ),
          ],
        ],
      ),
    );
  }

  Widget _buildFilterToolbar(
    BuildContext context,
    TailscaleModel model,
    TailscaleSnapshot snapshot,
    int visibleCount,
  ) {
    final theme = Theme.of(context);
    return Row(
      children: [
        Expanded(
          child: SizedBox(
            height: 34,
            child: TextField(
              controller: _searchController,
              onChanged: model.setSearchQuery,
              style: theme.textTheme.bodyMedium?.copyWith(fontSize: 13),
              decoration: InputDecoration(
                isDense: true,
                hintText:
                    'Search Tailscale devices (hostname, 100.x IP, OS)...',
                hintStyle: theme.textTheme.bodySmall?.copyWith(
                  color: theme.hintColor,
                ),
                prefixIcon: const Icon(Icons.search_rounded, size: 17),
                suffixIcon: model.searchQuery.isNotEmpty
                    ? IconButton(
                        padding: EdgeInsets.zero,
                        icon: const Icon(Icons.clear_rounded, size: 16),
                        onPressed: () {
                          _searchController.clear();
                          model.setSearchQuery('');
                        },
                      )
                    : null,
                contentPadding:
                    const EdgeInsets.symmetric(horizontal: 10, vertical: 7),
              ),
            ),
          ),
        ),
        const SizedBox(width: 8),
        FilterChip(
          selected: model.onlineOnly,
          onSelected: model.setOnlineOnly,
          label: Text(
            'Online only',
            style: theme.textTheme.bodySmall?.copyWith(
              fontWeight:
                  model.onlineOnly ? FontWeight.w600 : FontWeight.normal,
            ),
          ),
          selectedColor: MyTheme.accent.withOpacity(0.16),
          checkmarkColor: MyTheme.accent,
          visualDensity: VisualDensity.compact,
        ),
        const SizedBox(width: 8),
        Text(
          '$visibleCount / ${snapshot.peers.length}',
          style: theme.textTheme.bodySmall?.copyWith(
            color: theme.textTheme.bodySmall?.color?.withOpacity(0.7),
          ),
        ),
      ],
    );
  }

  Widget _buildBody(
    BuildContext context,
    TailscaleModel model,
    TailscaleSnapshot snapshot,
    List<TailscalePeer> filteredPeers,
  ) {
    if (!model.hasLoadedOnce && model.isLoading) {
      return const Center(child: CircularProgressIndicator());
    }

    if (!snapshot.available || !snapshot.isRunning) {
      return _buildTroubleshootingEmptyState(
        context: context,
        icon: Icons.cloud_off_rounded,
        title: !snapshot.available
            ? 'Tailscale Daemon Unavailable'
            : 'Tailscale Not Running (${snapshot.backendState})',
        description: snapshot.hasError
            ? snapshot.error!
            : 'Ensure the Tailscale client is installed, signed in, and running (`tailscale up`) on this machine to discover peers across your Tailnet.',
        actionLabel: 'Retry Detection',
        onAction: () => model.refresh(),
      );
    }

    if (snapshot.peers.isEmpty) {
      return _buildTroubleshootingEmptyState(
        context: context,
        icon: Icons.devices_other_rounded,
        title: 'No Tailnet Peers Found',
        description: snapshot.hasError
            ? snapshot.error!
            : 'Your local Tailscale node is online, but no remote peers were reported. Sign in to Tailscale on your other Windows or macOS devices under the same Tailnet or check your ACL policy.',
        actionLabel: translate('Refresh'),
        onAction: () => model.refresh(),
      );
    }

    if (filteredPeers.isEmpty) {
      return _buildTroubleshootingEmptyState(
        context: context,
        icon: Icons.filter_alt_off_rounded,
        title: 'No Matching Devices',
        description:
            'No Tailscale peers match the current search query or online filter.',
        actionLabel: 'Reset Filters',
        onAction: () {
          _searchController.clear();
          model.setSearchQuery('');
          model.setOnlineOnly(false);
        },
      );
    }

    return ListView.separated(
      itemCount: filteredPeers.length,
      separatorBuilder: (_, __) => const SizedBox(height: 8),
      itemBuilder: (context, index) {
        return _TailscaleDeviceCard(
          peer: filteredPeers[index],
          onCopyIp: _copyText,
          onFillTarget: widget.onFillTarget,
        );
      },
    );
  }

  Widget _buildTroubleshootingEmptyState({
    required BuildContext context,
    required IconData icon,
    required String title,
    required String description,
    required String actionLabel,
    required VoidCallback onAction,
  }) {
    final theme = Theme.of(context);
    final extBorder = MyTheme.color(context).border3 ?? theme.dividerColor;
    return Center(
      child: ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: 440),
        child: Container(
          padding: const EdgeInsets.all(20),
          decoration: BoxDecoration(
            color: theme.cardColor.withOpacity(0.65),
            borderRadius: BorderRadius.circular(12),
            border: Border.all(color: extBorder),
          ),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              Icon(icon, size: 36, color: MyTheme.accent),
              const SizedBox(height: 10),
              Text(
                title,
                textAlign: TextAlign.center,
                style: theme.textTheme.titleSmall?.copyWith(
                  fontWeight: FontWeight.w600,
                ),
              ),
              const SizedBox(height: 8),
              Text(
                description,
                textAlign: TextAlign.center,
                style: theme.textTheme.bodySmall?.copyWith(
                  height: 1.4,
                  color: theme.textTheme.bodySmall?.color?.withOpacity(0.8),
                ),
              ),
              const SizedBox(height: 14),
              ElevatedButton.icon(
                onPressed: onAction,
                icon: const Icon(Icons.refresh_rounded, size: 16),
                label: Text(actionLabel),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

class _TailscaleDeviceCard extends StatefulWidget {
  final TailscalePeer peer;
  final ValueChanged<String> onCopyIp;
  final ValueChanged<String>? onFillTarget;

  const _TailscaleDeviceCard({
    required this.peer,
    required this.onCopyIp,
    this.onFillTarget,
  });

  @override
  State<_TailscaleDeviceCard> createState() => _TailscaleDeviceCardState();
}

class _TailscaleDeviceCardState extends State<_TailscaleDeviceCard> {
  bool _hovered = false;

  @override
  Widget build(BuildContext context) {
    final peer = widget.peer;
    final theme = Theme.of(context);
    final isDark = theme.brightness == Brightness.dark;
    final extBorder = MyTheme.color(context).border3 ?? theme.dividerColor;
    final target = peer.effectiveConnectTarget;
    final canConnect = target.isNotEmpty;

    final pathColors = _pathBadgeColors(peer.resolvedPathKind, isDark);
    final profile = peer.recommendedProfile;

    return MouseRegion(
      onEnter: (_) => setState(() => _hovered = true),
      onExit: (_) => setState(() => _hovered = false),
      child: InkWell(
        borderRadius: BorderRadius.circular(10),
        onTap: canConnect ? () => widget.onFillTarget?.call(target) : null,
        onDoubleTap: canConnect ? () => connect(context, target) : null,
        child: Container(
          padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 11),
          decoration: BoxDecoration(
            color: theme.cardColor,
            borderRadius: BorderRadius.circular(10),
            border: Border.all(
              color: _hovered ? MyTheme.accent.withOpacity(0.7) : extBorder,
              width: _hovered ? 1.2 : 1.0,
            ),
          ),
          child: Row(
            crossAxisAlignment: CrossAxisAlignment.center,
            children: [
              _buildOsAvatar(context, peer, isDark),
              const SizedBox(width: 12),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Row(
                      children: [
                        Container(
                          width: 8,
                          height: 8,
                          decoration: BoxDecoration(
                            shape: BoxShape.circle,
                            color: peer.online
                                ? const Color(0xFF16A34A)
                                : Colors.grey,
                          ),
                        ),
                        const SizedBox(width: 7),
                        Expanded(
                          child: Text(
                            peer.displayName,
                            overflow: TextOverflow.ellipsis,
                            style: theme.textTheme.titleSmall?.copyWith(
                              fontWeight: FontWeight.w600,
                            ),
                          ),
                        ),
                      ],
                    ),
                    const SizedBox(height: 5),
                    Wrap(
                      spacing: 6,
                      runSpacing: 4,
                      crossAxisAlignment: WrapCrossAlignment.center,
                      children: [
                        _buildPillBadge(
                          context: context,
                          icon: pathColors.icon,
                          label: peer.pathBadgeLabel,
                          foreground: pathColors.foreground,
                          background: pathColors.background,
                          tooltip: peer.directAddr != null
                              ? 'Direct endpoint: ${peer.directAddr}'
                              : null,
                        ),
                        if (profile != null)
                          _buildPillBadge(
                            context: context,
                            icon: Icons.tune_rounded,
                            label: profile.badgeLabel,
                            foreground: isDark
                                ? const Color(0xFF93C5FD)
                                : const Color(0xFF1D4ED8),
                            background: isDark
                                ? const Color(0xFF1E3A8A).withOpacity(0.45)
                                : const Color(0xFFDBEAFE),
                            tooltip: profile.detailSummary,
                          ),
                      ],
                    ),
                    const SizedBox(height: 5),
                    Row(
                      children: [
                        if (peer.primaryIp.isNotEmpty) ...[
                          InkWell(
                            borderRadius: BorderRadius.circular(4),
                            onTap: () => widget.onCopyIp(peer.primaryIp),
                            child: Padding(
                              padding: const EdgeInsets.symmetric(
                                  horizontal: 2, vertical: 1),
                              child: Row(
                                mainAxisSize: MainAxisSize.min,
                                children: [
                                  Text(
                                    peer.primaryIp,
                                    style: theme.textTheme.bodySmall?.copyWith(
                                      fontFamily: 'monospace',
                                      fontWeight: FontWeight.w500,
                                    ),
                                  ),
                                  const SizedBox(width: 4),
                                  Icon(
                                    Icons.copy_rounded,
                                    size: 12,
                                    color: theme.hintColor,
                                  ),
                                ],
                              ),
                            ),
                          ),
                          const SizedBox(width: 10),
                        ],
                        if (peer.dnsName.isNotEmpty)
                          Expanded(
                            child: Tooltip(
                              message: peer.dnsName,
                              child: Text(
                                peer.dnsName,
                                overflow: TextOverflow.ellipsis,
                                style: theme.textTheme.bodySmall?.copyWith(
                                  color: theme.textTheme.bodySmall?.color
                                      ?.withOpacity(0.65),
                                ),
                              ),
                            ),
                          )
                        else
                          Text(
                            peer.osDisplayLabel,
                            style: theme.textTheme.bodySmall?.copyWith(
                              color: theme.textTheme.bodySmall?.color
                                  ?.withOpacity(0.65),
                            ),
                          ),
                      ],
                    ),
                  ],
                ),
              ),
              const SizedBox(width: 12),
              Row(
                mainAxisSize: MainAxisSize.min,
                children: [
                  SizedBox(
                    height: 30,
                    child: OutlinedButton.icon(
                      onPressed: canConnect
                          ? () => connect(context, target, isFileTransfer: true)
                          : null,
                      style: OutlinedButton.styleFrom(
                        padding: const EdgeInsets.symmetric(horizontal: 10),
                      ),
                      icon: const Icon(Icons.folder_open_rounded, size: 15),
                      label: Text(
                        translate('Transfer file'),
                        style: const TextStyle(fontSize: 12),
                      ),
                    ),
                  ),
                  const SizedBox(width: 8),
                  SizedBox(
                    height: 30,
                    child: ElevatedButton.icon(
                      onPressed:
                          canConnect ? () => connect(context, target) : null,
                      style: ElevatedButton.styleFrom(
                        padding: const EdgeInsets.symmetric(horizontal: 12),
                      ),
                      icon: const Icon(Icons.desktop_windows_rounded, size: 15),
                      label: Text(
                        translate('Connect'),
                        style: const TextStyle(fontSize: 12),
                      ),
                    ),
                  ),
                ],
              ),
            ],
          ),
        ),
      ),
    );
  }

  Widget _buildOsAvatar(
      BuildContext context, TailscalePeer peer, bool isDark) {
    final platform = peer.rustdeskPlatform;
    final IconData fallbackIcon;
    switch (peer.normalizedOs) {
      case 'ios':
        fallbackIcon = Icons.phone_iphone_rounded;
        break;
      case 'android':
        fallbackIcon = Icons.android_rounded;
        break;
      case 'macos':
        fallbackIcon = Icons.laptop_mac_rounded;
        break;
      case 'linux':
        fallbackIcon = Icons.terminal_rounded;
        break;
      default:
        fallbackIcon = Icons.desktop_windows_rounded;
        break;
    }

    return Container(
      width: 40,
      height: 40,
      decoration: BoxDecoration(
        color: isDark ? const Color(0xFF2C2F39) : const Color(0xFFE8EEF8),
        borderRadius: BorderRadius.circular(9),
      ),
      alignment: Alignment.center,
      child: platform.isNotEmpty
          ? getPlatformImage(platform, size: 24)
          : Icon(fallbackIcon, size: 22, color: MyTheme.accent),
    );
  }

  _BadgeStyle _pathBadgeColors(TailscalePathKind kind, bool isDark) {
    switch (kind) {
      case TailscalePathKind.direct:
        return _BadgeStyle(
          icon: Icons.bolt_rounded,
          foreground:
              isDark ? const Color(0xFF4ADE80) : const Color(0xFF15803D),
          background: isDark
              ? const Color(0xFF14532D).withOpacity(0.45)
              : const Color(0xFFDCFCE7),
        );
      case TailscalePathKind.relay:
        return _BadgeStyle(
          icon: Icons.alt_route_rounded,
          foreground:
              isDark ? const Color(0xFFFBBF24) : const Color(0xFFB45309),
          background: isDark
              ? const Color(0xFF78350F).withOpacity(0.45)
              : const Color(0xFFFEF3C7),
        );
      case TailscalePathKind.offline:
        return _BadgeStyle(
          icon: Icons.circle_outlined,
          foreground: isDark ? Colors.grey.shade400 : Colors.grey.shade700,
          background: isDark
              ? Colors.grey.shade800.withOpacity(0.6)
              : Colors.grey.shade200,
        );
      case TailscalePathKind.self:
      case TailscalePathKind.unknown:
        return _BadgeStyle(
          icon: Icons.hub_outlined,
          foreground:
              isDark ? const Color(0xFF93C5FD) : const Color(0xFF1D4ED8),
          background: isDark
              ? const Color(0xFF1E3A8A).withOpacity(0.4)
              : const Color(0xFFDBEAFE),
        );
    }
  }
}

class _BadgeStyle {
  final IconData icon;
  final Color foreground;
  final Color background;

  const _BadgeStyle({
    required this.icon,
    required this.foreground,
    required this.background,
  });
}

Widget _buildPillBadge({
  required BuildContext context,
  required IconData icon,
  required String label,
  required Color foreground,
  required Color background,
  String? tooltip,
}) {
  final badge = Container(
    padding: const EdgeInsets.symmetric(horizontal: 7, vertical: 2),
    decoration: BoxDecoration(
      color: background,
      borderRadius: BorderRadius.circular(12),
    ),
    child: Row(
      mainAxisSize: MainAxisSize.min,
      children: [
        Icon(icon, size: 12, color: foreground),
        const SizedBox(width: 4),
        Text(
          label,
          style: TextStyle(
            fontSize: 11,
            fontWeight: FontWeight.w600,
            color: foreground,
          ),
        ),
      ],
    ),
  );
  if (tooltip != null && tooltip.isNotEmpty) {
    return Tooltip(message: tooltip, child: badge);
  }
  return badge;
}
