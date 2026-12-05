// ---- clairmap 补丁（2026-12-04，clairmap-worker 接入 UnRAR，ADR-0036 D65 第 4 点）----
// 本文件被修改过，修改点都以“clairmap 补丁”标注，清单与理由见 PATCHES.md，套用脚本 patch_unrar.py。
// 按 unRAR 许可：unRAR 源码（含修改后的版本）不得用于开发 RAR（WinRAR）兼容的压缩器。
// ---- 补丁结束 ----

#include "rar.hpp"

void FileHeader::Reset(size_t SubDataSize)
{
  SubData.resize(SubDataSize);
  BaseBlock::Reset();
  FileHash.Init(HASH_NONE);
  FileNameRaw.clear(); // clairmap 补丁
  FileNameDecoded.clear();
  HasUnicodeName=false;
  RedirNameRaw.clear();
  mtime.Reset();
  atime.Reset();
  ctime.Reset();
  SplitBefore=false;
  SplitAfter=false;

  UnknownUnpSize=0;

  SubFlags=0; // Important for RAR 3.0 subhead.
  
  CryptMethod=CRYPT_NONE;
  Encrypted=false;
  SaltSet=false;
  UsePswCheck=false;
  UseHashKey=false;
  Lg2Count=0;

  Solid=false;
  Dir=false;
  WinSize=0;
  Inherited=false;
  SubBlock=false;
  CommentInHeader=false;
  Version=false;
  LargeFile=false;

  RedirType=FSREDIR_NONE;
  RedirNameRaw.clear(); // clairmap 补丁
  DirTarget=false;
  UnixOwnerSet=false;
}


/*
FileHeader& FileHeader::operator = (FileHeader &hd)
{
  SubData.Reset();
  memcpy(this,&hd,sizeof(*this));
  SubData.CleanData();
  SubData=hd.SubData;
  return *this;
}
*/


void MainHeader::Reset()
{
  *this={};
}
