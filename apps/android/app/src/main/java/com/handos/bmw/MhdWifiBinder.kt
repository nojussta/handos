package com.handos.bmw

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import java.net.DatagramPacket
import java.net.DatagramSocket
import java.net.Inet4Address
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.NetworkInterface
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

    fun findEthernetNetwork(context: Context): Network? {
        val cm = context.getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager ?: return null
        val ethNetworks = cm.allNetworks.filter { network ->
            val caps = cm.getNetworkCapabilities(network)
            caps != null && (
                caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET) ||
                    caps.hasTransport(NetworkCapabilities.TRANSPORT_USB)
                )
        }
        return ethNetworks.firstOrNull { net ->
            val lp = cm.getLinkProperties(net)
            lp?.linkAddresses?.any { (it.address as? Inet4Address)?.isLinkLocalAddress == true } == true
        } ?: ethNetworks.firstOrNull()
    }

    fun bindProcessToEthernet(context: Context): Boolean {
        val cm = context.getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager ?: return false
        val ethNetwork = findEthernetNetwork(context)
        return if (ethNetwork != null) {
            cm.bindProcessToNetwork(ethNetwork)
        } else {
            false
        }
    }

    /**
     * Sends BMW ZGW_SEARCH (UDP 6811) over the Ethernet network to discover the car's IP and VIN.
     * Returns (hostPort, vinOrNull), e.g. ("169.254.28.38:6801", "WBA2J5C02L7E01916").
     */
    fun discoverEnetZgw(network: Network?, timeoutMs: Int = 1200): Pair<String, String?>? {
        val cmTargetHosts = listOf("169.254.255.255", "255.255.255.255")
        val zgwReq = byteArrayOf(0x00, 0x00, 0x00, 0x00, 0x00, 0x11)
        val localBindAddr: InetAddress? = if (network == null) {
            runCatching {
                NetworkInterface.getNetworkInterfaces()?.toList()
                    ?.filter { it.isUp && !it.isLoopback }
                    ?.flatMap { it.interfaceAddresses }
                    ?.mapNotNull { it.address as? Inet4Address }
                    ?.firstOrNull { it.isLinkLocalAddress }
            }.getOrNull()
        } else {
            null
        }

        return runCatching {
            val socket = if (localBindAddr != null) {
                DatagramSocket(0, localBindAddr)
            } else {
                DatagramSocket()
            }
            socket.use { sock ->
                sock.broadcast = true
                sock.soTimeout = timeoutMs
                network?.bindSocket(sock)
                for (bcast in cmTargetHosts) {
                    val pkt = DatagramPacket(zgwReq, zgwReq.size, InetAddress.getByName(bcast), 6811)
                    runCatching { sock.send(pkt) }
                }
                val buf = ByteArray(1024)
                val reply = DatagramPacket(buf, buf.size)
                sock.receive(reply)
                val ip = reply.address?.hostAddress ?: return@use null
                val text = String(reply.data, 0, reply.length, Charsets.US_ASCII)
                val vinIdx = text.indexOf("BMWVIN")
                val vin = if (vinIdx >= 0 && text.length >= vinIdx + 23) {
                    text.substring(vinIdx + 6, vinIdx + 23)
                } else {
                    null
                }
                "$ip:6801" to vin
            }
        }.getOrNull()
    }

    fun clearBinding(context: Context) {
        val cm = context.getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager ?: return
        cm.bindProcessToNetwork(null)
    }
}
