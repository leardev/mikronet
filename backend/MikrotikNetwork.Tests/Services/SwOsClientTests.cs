using MikrotikNetwork.Api.Services;

namespace MikrotikNetwork.Tests.Services;

public class SwOsClientTests
{
    [Fact]
    public void ParseJsObject_ParsesSystemResponse()
    {
        var input = "{upt:0x4181ce91,mac:'744d2820005f',brd:'4353533332362d3234472d32532b',ver:'322e3138',temp:0x00000037,ip:0x0564080a}";
        var result = SwOsClient.ParseJsObject(input);

        Assert.Equal(0x4181ce91L, result["upt"]);
        Assert.Equal("744d2820005f", result["mac"]);
        Assert.Equal("4353533332362d3234472d32532b", result["brd"]);
        Assert.Equal(0x37L, result["temp"]);
        Assert.Equal(0x0564080aL, result["ip"]);
    }

    [Fact]
    public void ParseJsObject_ParsesArrayValues()
    {
        var input = "{prt:0x1a,sfp:0x02,nm:['537769746368203033','506f72742032']}";
        var result = SwOsClient.ParseJsObject(input);

        Assert.Equal(0x1aL, result["prt"]);
        Assert.Equal(0x02L, result["sfp"]);
        var nm = Assert.IsType<List<object>>(result["nm"]);
        Assert.Equal(2, nm.Count);
        Assert.Equal("537769746368203033", nm[0]);
        Assert.Equal("506f72742032", nm[1]);
    }

    [Fact]
    public void ParseJsArray_ParsesDynamicHosts()
    {
        var input = "[{adr:'789a18d571a6',vid:0x0001,prt:0x18},{adr:'fc671f8c8043',vid:0x0096,prt:0x00}]";
        var result = SwOsClient.ParseJsArray(input);

        Assert.Equal(2, result.Count);
        Assert.Equal("789a18d571a6", result[0]["adr"]);
        Assert.Equal(1L, result[0]["vid"]);
        Assert.Equal(0x18L, result[0]["prt"]);
        Assert.Equal("fc671f8c8043", result[1]["adr"]);
        Assert.Equal(0x96L, result[1]["vid"]);
    }

    [Fact]
    public void ParseJsArray_EmptyArray()
    {
        var result = SwOsClient.ParseJsArray("[]");
        Assert.Empty(result);
    }

    [Fact]
    public void DecodeHexString_DecodesUtf8()
    {
        Assert.Equal("CSS326-24G-2S+", SwOsClient.DecodeHexString("4353533332362d3234472d32532b"));
        Assert.Equal("sw01.leehman.dev", SwOsClient.DecodeHexString("737730312e6c6565686d616e2e646576"));
        Assert.Equal("2.18", SwOsClient.DecodeHexString("322e3138"));
    }

    [Fact]
    public void DecodeHexString_HandlesNull()
    {
        Assert.Equal(string.Empty, SwOsClient.DecodeHexString(null));
        Assert.Equal(string.Empty, SwOsClient.DecodeHexString(""));
    }

    [Fact]
    public void DecodeMacAddress_FormatsCorrectly()
    {
        Assert.Equal("74:4D:28:20:00:5F", SwOsClient.DecodeMacAddress("744d2820005f"));
        Assert.Null(SwOsClient.DecodeMacAddress("short"));
        Assert.Null(SwOsClient.DecodeMacAddress(null));
    }

    [Fact]
    public void DecodeIpAddress_LittleEndian()
    {
        Assert.Equal("10.8.100.5", SwOsClient.DecodeIpAddress(0x0564080aL));
        Assert.Null(SwOsClient.DecodeIpAddress(0L));
        Assert.Null(SwOsClient.DecodeIpAddress(null));
    }

    [Fact]
    public void GetLong_ReturnsValue()
    {
        var data = new Dictionary<string, object> { ["upt"] = 100L, ["str"] = "text" };
        Assert.Equal(100L, SwOsClient.GetLong(data, "upt"));
        Assert.Equal(0L, SwOsClient.GetLong(data, "missing"));
        Assert.Equal(42L, SwOsClient.GetLong(data, "missing", 42));
        Assert.Equal(0L, SwOsClient.GetLong(data, "str")); // non-long returns default
    }

    [Fact]
    public void GetLongList_ReturnsValues()
    {
        var data = new Dictionary<string, object>
        {
            ["spd"] = new List<object> { 2L, 7L, 3L }
        };
        var list = SwOsClient.GetLongList(data, "spd");
        Assert.Equal(3, list.Count);
        Assert.Equal(2L, list[0]);
        Assert.Equal(7L, list[1]);
        Assert.Equal(3L, list[2]);
    }

    [Fact]
    public void GetStringList_ReturnsValues()
    {
        var data = new Dictionary<string, object>
        {
            ["nm"] = new List<object> { "616263", "646566" }
        };
        var list = SwOsClient.GetStringList(data, "nm");
        Assert.Equal(2, list.Count);
        Assert.Equal("616263", list[0]);
    }

    [Fact]
    public void ParseJsObject_HandlesBitmaskValues()
    {
        var input = "{en:0x030002c1,lnk:0x030002c1}";
        var result = SwOsClient.ParseJsObject(input);

        var en = (long)result["en"];
        // Port 1 (bit 0) should be set
        Assert.True((en & 1) != 0);
        // Port 7 (bit 6) should be set
        Assert.True((en & (1L << 6)) != 0);
    }
}
