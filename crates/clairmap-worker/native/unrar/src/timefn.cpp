// ---- clairmap 补丁（2026-12-04，clairmap-worker 接入 UnRAR，ADR-0036 D65 第 4 点）----
// 本文件被修改过，修改点都以“clairmap 补丁”标注，清单与理由见 PATCHES.md，套用脚本 patch_unrar.py。
// 按 unRAR 许可：unRAR 源码（含修改后的版本）不得用于开发 RAR（WinRAR）兼容的压缩器。
// ---- 补丁结束 ----

#include "rar.hpp"

// clairmap 补丁：公历日期与天数（自 1970-01-01）的互转，纯整数算术。
// 出自 Howard Hinnant 的 chrono 库文档（公有领域）。对 3 月 1 日为界的“年”做 400 年周期的拆分。
static int64 DaysFromCivil(int64 y, uint m, uint d)
{
  y -= m <= 2;
  const int64 era = (y >= 0 ? y : y-399) / 400;
  const uint yoe = (uint)(y - era * 400);            // [0, 399]
  const uint doy = (153*(m + (m > 2 ? -3 : 9)) + 2)/5 + d-1; // [0, 365]
  const uint doe = yoe * 365 + yoe/4 - yoe/100 + doy;        // [0, 146096]
  return era * 146097 + (int64_t)doe - 719468;
}

static void CivilFromDays(int64 z, uint *y, uint *m, uint *d)
{
  z += 719468;
  const int64 era = (z >= 0 ? z : z - 146096) / 146097;
  const uint64 doe = (uint64_t)(z - era * 146097);          // [0, 146096]
  const uint64 yoe = (doe - doe/1460 + doe/36524 - doe/146096) / 365; // [0, 399]
  const int64 yy = (int64_t)yoe + era * 400;
  const uint64 doy = doe - (365*yoe + yoe/4 - yoe/100);     // [0, 365]
  const uint64 mp = (5*doy + 2)/153;                        // [0, 11]
  const uint64 dd = doy - (153*mp+2)/5 + 1;                 // [1, 31]
  const uint64 mm = mp + (mp < 10 ? 3 : (uint64_t)-9);      // [1, 12]
  *y = (uint)(yy + (mm <= 2));
  *m = (uint)mm;
  *d = (uint)dd;
}

void RarTime::GetLocal(RarLocalTime *lt)
{
  // clairmap 补丁：按 UTC 做纯算术换算，不调 localtime / TzSpecificLocalTimeToSystemTime（不读时区）。
  // 算法是 Howard Hinnant 的 days_from_civil / civil_from_days（公有领域）。
  static const uint64 NS_PER_DAY=86400000000000ULL;
  static const int64 DAYS_1601_TO_1970=134774; // 1601-01-01 到 1970-01-01 的天数
  const int64 Days=(int64)(itime/NS_PER_DAY);
  const uint64 Left=itime%NS_PER_DAY;
  lt->Hour=(uint)(Left/3600000000000ULL);
  lt->Minute=(uint)(Left%3600000000000ULL/60000000000ULL);
  lt->Second=(uint)(Left%60000000000ULL/1000000000ULL);
  lt->Reminder=(uint)(Left%1000000000ULL);
  CivilFromDays(Days-DAYS_1601_TO_1970,&lt->Year,&lt->Month,&lt->Day);
  const int64 WeekDay=(Days-DAYS_1601_TO_1970+4)%7; // 1970-01-01 是星期四
  lt->wDay=(uint)(WeekDay<0 ? WeekDay+7:WeekDay);
  lt->yDay=(uint)(DaysFromCivil(lt->Year,lt->Month,lt->Day)-DaysFromCivil(lt->Year,1,1));
}

void RarTime::SetLocal(RarLocalTime *lt)
{
  // clairmap 补丁：GetLocal 的逆运算，同样是纯算术的 UTC 换算，不调 mktime / TzSpecificLocalTimeToSystemTime。
  // 月、日、时、分、秒超出正常范围时结果按算术外推（与 mktime 的归一化一致），不报错。
  static const uint64 NS_PER_DAY=86400000000000ULL;
  static const int64 DAYS_1601_TO_1970=134774;
  const int64 Days=DaysFromCivil(lt->Year,lt->Month,lt->Day)+DAYS_1601_TO_1970;
  itime=(uint64)Days*NS_PER_DAY+(uint64)lt->Hour*3600000000000ULL+
        (uint64)lt->Minute*60000000000ULL+(uint64)lt->Second*1000000000ULL+(uint64)lt->Reminder%1000000000ULL;
  if (RawKind==RAW_DOS)
  {
    // RAR4 的 EXTTIME：上游在 DOS 时间的本地表示上加一秒与 100 ns 增量后再 SetLocal，
    // 这里把加上的部分记进 RawNs，原始的 DOS 时间字不动。
    const uint DosSecond=(uint)(RawValue&0x1f)*2;
    const uint Extra=lt->Second>=DosSecond && lt->Second<=DosSecond+1 ? lt->Second-DosSecond:0;
    RawNs=Extra*1000000000u+(uint32)(lt->Reminder%1000000000u);
  }
}

#ifdef _WIN_ALL
void RarTime::GetWinFT(FILETIME *ft)
{
  _ULARGE_INTEGER ul;
  ul.QuadPart=GetWin();
  ft->dwLowDateTime=ul.LowPart;
  ft->dwHighDateTime=ul.HighPart;
}


void RarTime::SetWinFT(FILETIME *ft)
{
  _ULARGE_INTEGER ul = {ft->dwLowDateTime, ft->dwHighDateTime};
  SetWin(ul.QuadPart);
}
#endif


// Get 64-bit representation of Windows FILETIME (100ns since 01.01.1601).
uint64 RarTime::GetWin()
{
  return itime/(TICKS_PER_SECOND/10000000);
}


// Set 64-bit representation of Windows FILETIME (100ns since 01.01.1601).
void RarTime::SetWin(uint64 WinTime)
{
  itime=WinTime*(TICKS_PER_SECOND/10000000);
  RawKind=RAW_WIN; // clairmap 补丁：记下原始值
  RawValue=WinTime;
  RawNs=0;
}


time_t RarTime::GetUnix()
{
  return time_t(GetUnixNS()/1000000000);
}


void RarTime::SetUnix(time_t ut)
{
  if (sizeof(ut)>4)
    SetUnixNS(uint64(ut)*1000000000);
  else
  {
    // Convert 32-bit and possibly signed time_t to uint32 first,
    // uint64 cast is not enough. Otherwise sign can expand to 64 bits.
    SetUnixNS(uint64(uint32(ut))*1000000000);
  }
}


// Get the high precision Unix time in nanoseconds since 01-01-1970.
uint64 RarTime::GetUnixNS()
{
  const uint64 ushift=11644473600000000000ULL; // ns between 01-01-1601 and 01-01-1970.
  return itime*(1000000000/TICKS_PER_SECOND)-ushift;
}


// Set the high precision Unix time in nanoseconds since 01-01-1970.
void RarTime::SetUnixNS(uint64 ns)
{
  const uint64 ushift=11644473600000000000ULL; // ns between 01-01-1601 and 01-01-1970.
  itime=(ns+ushift)/(1000000000/TICKS_PER_SECOND);
  RawKind=RAW_UNIX; // clairmap 补丁：记下原始值
  RawValue=ns/1000000000;
  RawNs=(uint32)(ns%1000000000);
}


uint RarTime::GetDos()
{
  RarLocalTime lt;
  GetLocal(&lt);
  uint DosTime=(lt.Second/2)|(lt.Minute<<5)|(lt.Hour<<11)|
               (lt.Day<<16)|(lt.Month<<21)|((lt.Year-1980)<<25);
  return DosTime;
}


void RarTime::SetDos(uint DosTime)
{
  RarLocalTime lt;
  lt.Second=(DosTime & 0x1f)*2;
  lt.Minute=(DosTime>>5) & 0x3f;
  lt.Hour=(DosTime>>11) & 0x1f;
  lt.Day=(DosTime>>16) & 0x1f;
  lt.Month=(DosTime>>21) & 0x0f;
  lt.Year=(DosTime>>25)+1980;
  lt.Reminder=0;
  RawKind=RAW_DOS; // clairmap 补丁：记下原始的 DOS 时间字
  RawValue=DosTime;
  RawNs=0;
  SetLocal(&lt);
}


void RarTime::GetText(wchar *DateStr,size_t MaxSize,bool FullMS)
{
  if (IsSet())
  {
    RarLocalTime lt;
    GetLocal(&lt);
    if (FullMS)
      swprintf(DateStr,MaxSize,L"%u-%02u-%02u %02u:%02u:%02u,%09u",lt.Year,lt.Month,lt.Day,lt.Hour,lt.Minute,lt.Second,lt.Reminder*(1000000000/TICKS_PER_SECOND));
    else
      swprintf(DateStr,MaxSize,L"%u-%02u-%02u %02u:%02u",lt.Year,lt.Month,lt.Day,lt.Hour,lt.Minute);
  }
  else
  {
    // We use escape before '?' to avoid weird C trigraph characters.
    wcsncpyz(DateStr,L"\?\?\?\?-\?\?-\?\? \?\?:\?\?",MaxSize);
  }
}


#ifndef SFX_MODULE
void RarTime::SetIsoText(const wchar *TimeText)
{
  int Field[6];
  memset(Field,0,sizeof(Field));
  for (uint DigitCount=0;*TimeText!=0;TimeText++)
    if (IsDigit(*TimeText))
    {
      int FieldPos=DigitCount<4 ? 0:(DigitCount-4)/2+1;
      if (FieldPos<ASIZE(Field))
        Field[FieldPos]=Field[FieldPos]*10+*TimeText-'0';
      DigitCount++;
    }
  RarLocalTime lt;
  lt.Second=Field[5];
  lt.Minute=Field[4];
  lt.Hour=Field[3];
  lt.Day=Field[2]==0 ? 1:Field[2];
  lt.Month=Field[1]==0 ? 1:Field[1];
  lt.Year=Field[0];
  lt.Reminder=0;
  SetLocal(&lt);
}
#endif


#ifndef SFX_MODULE
void RarTime::SetAgeText(const wchar *TimeText)
{
  uint Seconds=0,Value=0;
  for (uint I=0;TimeText[I]!=0;I++)
  {
    wchar Ch=TimeText[I];
    if (IsDigit(Ch))
      Value=Value*10+Ch-'0';
    else
    {
      switch(etoupperw(Ch))
      {
        case 'D':
          Seconds+=Value*24*3600;
          break;
        case 'H':
          Seconds+=Value*3600;
          break;
        case 'M':
          Seconds+=Value*60;
          break;
        case 'S':
          Seconds+=Value;
          break;
      }
      Value=0;
    }
  }
  SetCurrentTime();
  itime-=uint64(Seconds)*TICKS_PER_SECOND;
}
#endif


void RarTime::SetCurrentTime()
{
#ifdef _WIN_ALL
  FILETIME ft;
  SYSTEMTIME st;
  GetSystemTime(&st);
  SystemTimeToFileTime(&st,&ft);
  SetWinFT(&ft);
#else
  time_t st;
  time(&st);
  SetUnix(st);
#endif
  RawKind=RAW_NONE; // clairmap 补丁：当前时间不是头部里记录的时间
}


// Add the specified signed number of nanoseconds.
void RarTime::Adjust(int64 ns)
{
  ns/=1000000000/TICKS_PER_SECOND; // Convert ns to internal ticks.
  itime+=(uint64)ns;
  if (RawKind==RAW_UNIX) // clairmap 补丁：RAR5 的 UNIX_NS 增量一并记下
    RawNs+=(uint32)ns;
}


#ifndef SFX_MODULE
const wchar *GetMonthName(uint Month)
{
  return uiGetMonthName(Month);
}
#endif


bool IsLeapYear(uint Year)
{
  return (Year&3)==0 && (Year%100!=0 || Year%400==0);
}
