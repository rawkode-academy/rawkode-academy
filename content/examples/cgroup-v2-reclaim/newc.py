import gzip, pathlib, sys, os
root=pathlib.Path(sys.argv[1])
files=[(str(p.relative_to(root)),p,p.stat().st_mode,i) for i,p in enumerate(sorted(root.rglob("*")),1)]
with gzip.open(sys.argv[2],"wb",compresslevel=2) as o:
    entries=[(name,p.read_bytes() if p.is_file() else b"", mode, ino) for name,p,mode,ino in files]
    entries.append(("TRAILER!!!",b"",0,len(entries)+1))
    for name, data,mode,ino in entries:
        bname=name.encode()+b"\0"
        hdr=b"070701"+b"".join(f"{k:08x}".encode() for k in (ino,mode,0,0,1,0,len(data),0,0,0,0,len(bname),0))
        o.write(hdr+bname+b"\0"*((-len(hdr+bname))%4))
        o.write(data+b"\0"*((-len(data))%4))
