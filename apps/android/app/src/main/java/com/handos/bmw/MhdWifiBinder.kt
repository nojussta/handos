package com.handos.bmw

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import java.net.Inet4Address
import java.net.InetSocketAddress
import java.net.Socket

/**
 * Ensures TCP traffic to the MHD Universal WiFi adapter (192.168.4.1:6801)
 * stays routed over WiFi even when Android detects no internet on the MHD AP.
 */
object MhdWifiBinder {
    fun findWifiNetworks(context: Context): List<Network> {
        val cm = context.getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager ?: return emptyList()
        return cm.allNetworks.filter { network ->
            val caps = cm.getNetworkCapabilities(network)
            caps != null && caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI)
        }
    }

    fun findWifiNetwork(context: Context): Network? {
        val cm = context.getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager ?: return null
        val wifiNetworks = findWifiNetworks(context)
        // Prefer a WiFi network whose gateway or addresses are in 192.168.4.x, or an unvalidated
        // WiFi network (MHD AP has no internet).
        return wifiNetworks.firstOrNull { net ->
            val lp = cm.getLinkProperties(net)
            lp?.linkAddresses?.any { it.address?.hostAddress?.startsWith("192.168.4.") == true } == true
        } ?: wifiNetworks.firstOrNull { net ->
            val caps = cm.getNetworkCapabilities(net)
            caps != null && !caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_VALIDATED)
        } ?: wifiNetworks.firstOrNull()
    }

    fun getWifiGatewayHost(context: Context): String? {
        val cm = context.getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager ?: return null
        val wifiNetwork = findWifiNetwork(context) ?: return null
        val linkProps = cm.getLinkProperties(wifiNetwork) ?: return null
        val gateway = linkProps.routes
            .firstOrNull { it.isDefaultRoute && it.gateway is Inet4Address }
            ?.gateway
            ?: linkProps.routes.firstOrNull { it.gateway is Inet4Address }?.gateway
        return gateway?.hostAddress
    }

    fun probeTcpEndpoint(network: Network?, hostPort: String, timeoutMs: Int = 2000): Boolean {
        val idx = hostPort.lastIndexOf(':')
        if (idx <= 0 || idx >= hostPort.length - 1) return false
        val host = hostPort.substring(0, idx).trim()
        val port = hostPort.substring(idx + 1).trim().toIntOrNull() ?: return false
        val networksToTry: List<Network?> = if (network != null) listOf(network, null) else listOf(null)
        for (net in networksToTry) {
            val ok = try {
                val socket = net?.socketFactory?.createSocket() ?: Socket()
                socket.use { s ->
                    s.connect(InetSocketAddress(host, port), timeoutMs)
                    true
                }
            } catch (_: Exception) {
                false
            }
            if (ok) return true
        }
        return false
    }

    fun bindProcessToWifi(context: Context): Boolean {
        val cm = context.getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager ?: return false
        val wifiNetwork = findWifiNetwork(context)
        return if (wifiNetwork != null) {
            cm.bindProcessToNetwork(wifiNetwork)
        } else {
            false
        }
    }

    fun clearBinding(context: Context) {
        val cm = context.getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager ?: return
        cm.bindProcessToNetwork(null)
    }
}
