using System;
using System.Collections.Generic;
using System.Net;
using System.Net.Sockets;
using System.Text;
using System.Threading;

// Devices on the network that only say that they are there: UPnP's discovery (SSDP) and the
// descriptions that it leads to.
public class PretendDevices {
    class Device { public string Id, Type, Path, Description; }
    readonly List<Device> devices = new List<Device>();
    readonly IPAddress address;
    readonly TcpListener web;
    readonly Socket multicast;
    static readonly IPEndPoint Group = new IPEndPoint(IPAddress.Parse("239.255.255.250"), 1900);
    volatile bool stopped;

    public PretendDevices(string address) {
        this.address = IPAddress.Parse(address);
        web = new TcpListener(this.address, 0);
        web.Start();
        multicast = new Socket(AddressFamily.InterNetwork, SocketType.Dgram, ProtocolType.Udp);
        multicast.SetSocketOption(SocketOptionLevel.Socket, SocketOptionName.ReuseAddress, true);
        multicast.Bind(new IPEndPoint(IPAddress.Any, 1900));
        multicast.SetSocketOption(SocketOptionLevel.IP, SocketOptionName.AddMembership, new MulticastOption(Group.Address, this.address));
        multicast.SetSocketOption(SocketOptionLevel.IP, SocketOptionName.MulticastInterface, this.address.GetAddressBytes());
        multicast.SetSocketOption(SocketOptionLevel.IP, SocketOptionName.MulticastTimeToLive, 1);
    }

    string Root { get { return "http://" + address + ":" + ((IPEndPoint)web.LocalEndpoint).Port; } }

    public void Add(string name, string type, string category) {
        string id = Guid.NewGuid().ToString();
        devices.Add(new Device { Id = id, Type = "urn:schemas-upnp-org:device:" + type, Path = "/" + id + ".xml", Description =
            "<?xml version=\"1.0\"?><root xmlns=\"urn:schemas-upnp-org:device-1-0\" xmlns:pnpx=\"http://schemas.microsoft.com/windows/pnpx/2005/11\" xmlns:df=\"http://schemas.microsoft.com/windows/2008/09/devicefoundation\">"
            + "<specVersion><major>1</major><minor>0</minor></specVersion><device><deviceType>urn:schemas-upnp-org:device:" + type + "</deviceType>"
            + "<pnpx:X_deviceCategory>" + category + "</pnpx:X_deviceCategory>"
            + "<friendlyName>" + name + "</friendlyName><manufacturer>Test</manufacturer><modelName>Test</modelName>"
            + "<UDN>uuid:" + id + "</UDN><serviceList/><presentationURL>" + Root + "/page</presentationURL></device></root>" });
    }

    public void Start() {
        new Thread(Serve) { IsBackground = true }.Start();
        new Thread(Answer) { IsBackground = true }.Start();
        new Thread(Announce) { IsBackground = true }.Start();
    }

    public void Stop() {
        foreach (Device device in devices) Notify(device, "ssdp:byebye");
        stopped = true;
        multicast.Close();
        web.Stop();
    }

    IEnumerable<string> Targets(Device device) {
        yield return "upnp:rootdevice";
        yield return "uuid:" + device.Id;
        yield return device.Type;
    }

    string About(Device device, string target) {
        return "CACHE-CONTROL: max-age=1800\r\nLOCATION: " + Root + device.Path + "\r\nSERVER: Test/1.0 UPnP/1.0 Test/1.0\r\nUSN: uuid:"
            + device.Id + (target.StartsWith("uuid:") ? "" : "::" + target) + "\r\n";
    }

    void Send(string text, EndPoint to) {
        try { multicast.SendTo(Encoding.ASCII.GetBytes(text + "\r\n"), to); } catch (Exception) { }
    }

    void Notify(Device device, string kind) {
        foreach (string target in Targets(device))
            Send("NOTIFY * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nNT: " + target + "\r\nNTS: " + kind + "\r\n" + About(device, target), Group);
    }

    void Announce() {
        while (!stopped) {
            foreach (Device device in devices) Notify(device, "ssdp:alive");
            Thread.Sleep(3000);
        }
    }

    void Answer() {
        byte[] buffer = new byte[4096];
        while (!stopped) {
            EndPoint from = new IPEndPoint(IPAddress.Any, 0);
            string text;
            try { text = Encoding.ASCII.GetString(buffer, 0, multicast.ReceiveFrom(buffer, ref from)); }
            catch (Exception) { continue; }
            if (!text.StartsWith("M-SEARCH")) continue;
            string wanted = "";
            foreach (string line in text.Split('\n'))
                if (line.StartsWith("ST:", StringComparison.OrdinalIgnoreCase)) wanted = line.Substring(3).Trim();
            foreach (Device device in devices)
                foreach (string target in Targets(device))
                    if (wanted == "ssdp:all" || wanted == target)
                        Send("HTTP/1.1 200 OK\r\nEXT:\r\nST: " + target + "\r\n" + About(device, target), from);
        }
    }

    public int Visits;

    void Serve() {
        while (!stopped) {
            try {
                using (TcpClient client = web.AcceptTcpClient()) {
                    byte[] buffer = new byte[4096];
                    string text = Encoding.ASCII.GetString(buffer, 0, client.GetStream().Read(buffer, 0, buffer.Length));
                    Device found = devices.Find(d => text.Contains(d.Path));
                    if (text.Contains(" /page")) Visits++;
                    string body = found != null ? found.Description : "<title>Pretend device</title>The page of a pretend device";
                    byte[] answer = Encoding.UTF8.GetBytes("HTTP/1.1 200 OK\r\nContent-Type: " + (found != null ? "text/xml" : "text/html")
                        + "\r\nConnection: close\r\nContent-Length: " + Encoding.UTF8.GetByteCount(body) + "\r\n\r\n" + body);
                    client.GetStream().Write(answer, 0, answer.Length);
                }
            } catch (Exception) { }
        }
    }
}
