// ---- clairmap 补丁（2026-12-04，clairmap-worker 接入 UnRAR，ADR-0036 D65 第 4 点）----
// 本文件被修改过，修改点都以“clairmap 补丁”标注，清单与理由见 PATCHES.md，套用脚本 patch_unrar.py。
// 按 unRAR 许可：unRAR 源码（含修改后的版本）不得用于开发 RAR（WinRAR）兼容的压缩器。
// ---- 补丁结束 ----

#ifndef _RAR_TIMEFN_
#define _RAR_TIMEFN_

struct RarLocalTime
{
  uint Year;
  uint Month;
  uint Day;
  uint Hour;
  uint Minute;
  uint Second;
  uint Reminder; // Part of time smaller than 1 second, represented in 1/REMINDER_PRECISION intervals.
  uint wDay;
  uint yDay;
};


class RarTime
{
  private:
    static const uint TICKS_PER_SECOND = 1000000000; // Internal precision.

    // Internal time representation in 1/TICKS_PER_SECOND since 01.01.1601.
    // We use nanoseconds here to handle the high precision Unix time.
    // It allows dates up to July 2185.
    //
    // If we'll ever need to extend the date range, we can define a lower
    // precision Windows version of TICKS_PER_SECOND. But then Unix and Windows
    // versions can differ in least significant digits of "lt" time output
    // for Unix archives.
    // Alternatively we can introduce 'bool HighPrecision' set to true
    // in SetUnixNS() and TicksPerSecond() instead of constant above.
    // It might be more reliable than defining TicksPerSecond variable,
    // which wouldn't survive memset of any structure hosting RarTime.
    // We would need to eliminate all such memsets in the entire code first.
    uint64 itime;

    // clairmap 补丁：头部里原始记录的时间，与 itime 分开保存、不做任何换算（嵌入方按 UTC 自行换算）。
    // RawKind：RAW_NONE 没有；RAW_DOS 是 DOS 时间字（RAR 2.x–4.x）；RAW_UNIX 是 Unix 秒（RAR5）；
    // RAW_WIN 是 Windows FILETIME（RAR5）。RawNs 是记录里另加的纳秒（RAR4 的 EXTTIME、RAR5 的 UNIX_NS）。
    uint64 RawValue;
    uint32 RawNs;
    byte RawKind;
  public:
    enum RawTimeKind { RAW_NONE=0, RAW_DOS=1, RAW_UNIX=2, RAW_WIN=3 };
    byte GetRawKind() const {return RawKind;}   // clairmap 补丁：嵌入方读取原始值
    uint64 GetRawValue() const {return RawValue;}
    uint32 GetRawNs() const {return RawNs;}
    // RarLocalTime::Reminder precision. Must be equal to TICKS_PER_SECOND.
    // Unlike TICKS_PER_SECOND, it is a public field.
    static const uint REMINDER_PRECISION = TICKS_PER_SECOND;
  public:
    RarTime() {Reset();}
    bool operator == (const RarTime &rt) const {return itime==rt.itime;}
    bool operator != (const RarTime &rt) const {return itime!=rt.itime;}
    bool operator < (const RarTime &rt)  const {return itime<rt.itime;}
    bool operator <= (const RarTime &rt) const {return itime<rt.itime || itime==rt.itime;}
    bool operator > (const RarTime &rt)  const {return itime>rt.itime;}
    bool operator >= (const RarTime &rt) const {return itime>rt.itime || itime==rt.itime;}

    void GetLocal(RarLocalTime *lt);
    void SetLocal(RarLocalTime *lt);
#ifdef _WIN_ALL
    void GetWinFT(FILETIME *ft);
    void SetWinFT(FILETIME *ft);
#endif
    uint64 GetWin();
    void SetWin(uint64 WinTime);
    time_t GetUnix();
    void SetUnix(time_t ut);
    uint64 GetUnixNS();
    void SetUnixNS(uint64 ns);
    uint GetDos();
    void SetDos(uint DosTime);
    void GetText(wchar *DateStr,size_t MaxSize,bool FullMS);
    void SetIsoText(const wchar *TimeText);
    void SetAgeText(const wchar *TimeText);
    void SetCurrentTime();
    void Reset() {itime=0; RawValue=0; RawNs=0; RawKind=RAW_NONE;} // clairmap 补丁：原始值一并清零
    bool IsSet() {return itime!=0;}
    void Adjust(int64 ns);
};

const wchar *GetMonthName(uint Month);
bool IsLeapYear(uint Year);

#endif
