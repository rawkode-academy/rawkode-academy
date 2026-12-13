import gzip, io, pathlib, sys, tarfile
d=pathlib.Path(sys.argv[1])
t=tarfile.open(d/'inputs/linux-virt.apk','r:gz',ignore_zeros=True)
a={n.name:n for n in t}
def read(p):return t.extractfile(a[p]).read()
k=next(n.rsplit('/',1)[0] for n in a if n.endswith('/modules.dep'))
mods={}
for line in read(k+'/modules.dep').decode().splitlines():
 name,deps=line.split(':',1); mods[name]=deps.split()
r=[]
def add(name):
 if name in r:return
 for n in mods[name]:add(n)
 r.append(name)
for n in mods:
 if n.endswith(('/virtio_blk.ko.gz','/ext4.ko.gz','/crc32c_generic.ko.gz')):add(n)
mod=d/'guest/lab/mod';mod.mkdir(parents=True,exist_ok=True)
for n in r: (mod/pathlib.Path(n).stem).write_bytes(gzip.decompress(read(k+'/'+n)))
(mod/'order').write_text(''.join('/lab/mod/'+pathlib.Path(n).stem+'\n' for n in r))
(d/'inputs/vmlinuz-apk').write_bytes(read('boot/vmlinuz-virt'))
