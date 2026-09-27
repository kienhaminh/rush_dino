#include <stdio.h>
#include <unistd.h>

int main(void) {
  printf("{\"sb_child\":%d,\"event\":\"running\"}\n", getpid());
  fflush(stdout);
  sleep(5);
  return 0;
}
