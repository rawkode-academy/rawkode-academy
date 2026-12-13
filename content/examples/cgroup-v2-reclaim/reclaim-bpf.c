#define _GNU_SOURCE
#include <fcntl.h>
#include <inttypes.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <time.h>
#include <unistd.h>
#include <sys/prctl.h>

enum { PAGE=4096, PAGES=24576, N=12000 };
static uint64_t rng=0xdecafbad2;
static uint64_t ns(void) {
  struct timespec t;
  if(clock_gettime(CLOCK_MONOTONIC,&t)) abort();
  return (uint64_t)t.tv_sec*1000000000+t.tv_nsec;
}
static size_t choose(void) {
  rng ^= rng<<13; rng ^= rng>>7; rng ^= rng<<17;
  return rng % PAGES;
}
static int cmp(const void *a,const void *b) {
  uint64_t x=*(const uint64_t*)a,y=*(const uint64_t*)b;
  return (x>y)-(x<y);
}
int main(int argc,char **argv) {
  if(argc != 3) return 2;
  int fd=open(argv[1],O_RDONLY);
  if(fd<0) {perror("open");return 2;}
  if(posix_fadvise(fd,0,0,POSIX_FADV_RANDOM)) return 2;
  unsigned char b[PAGE];
  uint64_t elapsed[N];
  unsigned long sum=0;
  for(int i=0;i<PAGES;i++) {
    if(pread(fd,b,sizeof(b),(off_t)i*PAGE)!=sizeof(b)) { perror("warm"); return 1; }
    sum+=b[i%PAGE];
  }
  if(prctl(PR_SET_NAME,argv[2][0]=='h'?"reclaim-high":"reclaim-base",0,0,0)) return 2;
  for(int i=0;i<N;i++) {
    off_t off=(off_t)choose()*PAGE;
    uint64_t a=ns();
    ssize_t n=pread(fd,b,sizeof(b),off);
    uint64_t z=ns();
    if(n!=sizeof(b)) { perror("pread"); return 1; }
    elapsed[i]=z-a; sum+=b[i%PAGE];
  }
  qsort(elapsed,N,sizeof(*elapsed),cmp);
  printf("CASE %s samples=%d p50_us=%.3f p95_us=%.3f p99_us=%.3f max_us=%.3f checksum=%lu\n",argv[2],N,elapsed[N/2-1]/1000.,elapsed[N*95/100-1]/1000.,elapsed[N*99/100-1]/1000.,elapsed[N-1]/1000.,sum);
  if(prctl(PR_SET_NAME,"reclaim-off",0,0,0)) return 2;
  close(fd);
  return 0;
}
