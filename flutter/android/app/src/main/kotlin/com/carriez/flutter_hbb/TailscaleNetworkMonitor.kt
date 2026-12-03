package com.carriez.flutter_hbb

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import android.os.Build
import android.util.Log
import ffi.FFI
import java.net.Inet4Address
import java.net.Inet6Address
import java.net.InetAddress
import java.net.NetworkInterface

/**
 * Monitors active Android VPN / tunnel interfaces for Tailscale addresses
 * (`100.64.0.0/10` and `fd7a:115c:a1e0::/48`) and synchronizes them into Rust
 * (`tailscale_bridge`) so TailDesk can bind its direct file-transfer listener
 * exclusively to the Tailscale interface without needing a desktop CLI binary.
 */
object TailscaleNetworkMonitor {
    private const val TAG = "TailscaleNetMon"

    @Volatile
    private var started = false

    @Volatile
    private var appContext: Context? = null

    fun start(context: Context) {
        val ctx = context.applicationContext
        appContext = ctx
        refresh(ctx)
        if (started) return
        started = true
        registerVpnCallback(ctx)
    }

    fun refresh(context: Context? = appContext): List<String> {
        val ctx = context?.applicationContext ?: return emptyList()
        val ips = collectTailscaleIps(ctx)
        runCatching {
            FFI.setLocalTailscaleIps(ips.joinToString(","))
        }.onFailure { err ->
            Log.w(TAG, "Failed to sync Tailscale IPs to Rust: ${err.message}")
        }
        return ips
    }

    private fun registerVpnCallback(context: Context) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.LOLLIPOP) return
        runCatching {
            val cm = context.getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager
                ?: return
            val request = NetworkRequest.Builder()
                .addTransportType(NetworkCapabilities.TRANSPORT_VPN)
                .removeCapability(NetworkCapabilities.NET_CAPABILITY_NOT_VPN)
                .build()
            cm.registerNetworkCallback(request, object : ConnectivityManager.NetworkCallback() {
                override fun onAvailable(network: Network) {
                    refresh(context)
                }

                override fun onLost(network: Network) {
                    refresh(context)
                }

                override fun onLinkPropertiesChanged(
                    network: Network,
                    linkProperties: android.net.LinkProperties
                ) {
                    refresh(context)
                }
            })
        }.onFailure { err ->
            Log.w(TAG, "Unable to register VPN network callback: ${err.message}")
        }
    }

    private fun collectTailscaleIps(context: Context): List<String> {
        val v4 = LinkedHashSet<String>()
        val v6 = LinkedHashSet<String>()

        fun record(addr: InetAddress?) {
            if (addr == null) return
            when (addr) {
                is Inet4Address -> {
                    if (isTailscaleIpv4(addr)) {
                        addr.hostAddress?.let { v4.add(it) }
                    }
                }
                is Inet6Address -> {
                    if (isTailscaleIpv6(addr)) {
                        addr.hostAddress?.substringBefore('%')?.let { v6.add(it) }
                    }
                }
            }
        }

        // Primary: official Android ConnectivityManager VPN LinkProperties (API 23+).
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
            runCatching {
                val cm = context.getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager
                val networks = cm?.allNetworks ?: emptyArray()
                for (net in networks) {
                    val caps = cm?.getNetworkCapabilities(net) ?: continue
                    if (!caps.hasTransport(NetworkCapabilities.TRANSPORT_VPN)) continue
                    val props = cm.getLinkProperties(net) ?: continue
                    for (linkAddr in props.linkAddresses) {
                        record(linkAddr.address)
                    }
                }
            }
        }

        // Secondary fallback: enumerate active up tunnel interfaces via Java NetworkInterface.
        runCatching {
            val interfaces = NetworkInterface.getNetworkInterfaces()
            while (interfaces != null && interfaces.hasMoreElements()) {
                val iface = interfaces.nextElement()
                if (!iface.isUp || iface.isLoopback) continue
                val name = iface.name?.lowercase().orEmpty()
                if (!name.startsWith("tun") && !name.startsWith("tailscale")) continue
                val addrs = iface.inetAddresses
                while (addrs.hasMoreElements()) {
                    record(addrs.nextElement())
                }
            }
        }

        return ArrayList<String>(v4.size + v6.size).apply {
            addAll(v4)
            addAll(v6)
        }
    }

    private fun isTailscaleIpv4(addr: Inet4Address): Boolean {
        val bytes = addr.address
        if (bytes.size != 4) return false
        val b0 = bytes[0].toInt() and 0xFF
        val b1 = bytes[1].toInt() and 0xFF
        // 100.64.0.0/10 (RFC 6598 CGNAT used by Tailscale)
        return b0 == 100 && (b1 and 0xC0) == 64
    }

    private fun isTailscaleIpv6(addr: Inet6Address): Boolean {
        val bytes = addr.address
        if (bytes.size != 16) return false
        // fd7a:115c:a1e0::/48
        return (bytes[0].toInt() and 0xFF) == 0xFD &&
            (bytes[1].toInt() and 0xFF) == 0x7A &&
            (bytes[2].toInt() and 0xFF) == 0x11 &&
            (bytes[3].toInt() and 0xFF) == 0x5C &&
            (bytes[4].toInt() and 0xFF) == 0xA1 &&
            (bytes[5].toInt() and 0xFF) == 0xE0
    }
}
