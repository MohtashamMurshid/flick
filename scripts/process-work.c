// process-work PID SECONDS: instructions, cycles, energy, and CPU time a process used over SECONDS (proc_pid_rusage). Build: clang -O2 -o process-work scripts/process-work.c
#include <libproc.h>
#include <stdio.h>
#include <stdlib.h>
#include <unistd.h>
#include <sys/resource.h>
#include <mach/mach_time.h>
int main(int argc, char **argv) {
  if (argc < 3) return 2;
  int pid = atoi(argv[1]); double secs = atof(argv[2]);
  struct rusage_info_v6 a, b;
  if (proc_pid_rusage(pid, RUSAGE_INFO_V6, (rusage_info_t *)&a)) { perror("rusage"); return 1; }
  usleep((useconds_t)(secs * 1e6));
  if (proc_pid_rusage(pid, RUSAGE_INFO_V6, (rusage_info_t *)&b)) { perror("rusage"); return 1; }
  double ins = (double)(b.ri_instructions - a.ri_instructions);
  double cyc = (double)(b.ri_cycles - a.ri_cycles);
  mach_timebase_info_data_t tb; mach_timebase_info(&tb);
  double cpu = (double)((b.ri_user_time + b.ri_system_time) - (a.ri_user_time + a.ri_system_time)) * tb.numer / tb.denom;
  double nj = (double)(b.ri_energy_nj - a.ri_energy_nj);
  double pins = (double)(b.ri_pinstructions - a.ri_pinstructions);
  printf("instr %.2fG/s  cycles %.2fG/s  pcore-instr %.0f%%  energy %.0f mW  cpu-time %.1f%%\n",
    ins / secs / 1e9, cyc / secs / 1e9, ins > 0 ? 100.0 * pins / ins : 0, nj / secs / 1e6, cpu / secs / 1e7);
  return 0;
}
