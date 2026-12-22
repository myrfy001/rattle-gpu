// Runs on a card code objects made of listings of the model and of probes by hand, and prints the words they leave.
//
//   runner addr                       allocates the memory and prints where the words of the model fall
//   runner load FILE KERNEL           says whether a code object loads and has the kernel
//   runner batch BUILD FILE...        the listings and the probes: kernels with no argument, in the memory of the
//                                     model, each file in its turn
//
// BUILD is a shell command. It runs after the memory is allocated, with DCU_HIGH in its environment: the high word
// of the device address, the word 0 of the model being at DCU_HIGH * 2 ^ 32. It makes, for a kernel of the name N,
// the code object obj/N.co, and writes the address it made them for to obj/high: a code object of another address
// would make the card fault, so none is run then. FILE holds one line a kernel:
//
//   N K G B INIT F [R [C]]      N       the name of the listing (`vadd`, `lds-sum`, ...) or of the probe
//                              K       the kernel's symbol in the code object
//                              G, B    the grid and the block, in X alone
//                              INIT    the words at the start, as index=value apart by commas, or `-` for none, with
//                                      before it, before a `:`, what comes before the launch: `keep:` for no kernel
//                                      of the runtime before it (no memset), or `after:NAME:` for the kernel NAME of a
//                                      line before, launched as its line says right before this one, with nothing
//                                      between: what a probe of the entry wants after a kernel that leaves something
//                                      in registers
//                              F       the words from F on are read after the run: as many as C says, or, without
//                                      C, as the first line of EXPECT says, which comes from the line after, if
//                                      that begins with `expect`
//                              R       the launch is repeated R times, each from the words of INIT, and the lines
//                                      left are counted; once where nothing is said
//                              C       the count of the words, for a probe
//
// A line `expect WORDS` after a kernel's line says what the model allows there, as lines apart by `|`; each line the
// card leaves is told apart: `within` when the model allows it, `outside` when it does not. The words of the first
// launch of each kernel go to out/NAME.txt as well, a word a line: a probe's are too many to read here.
//
// A line `code PATH [base]` says where the kernels of the lines after it are, until another such line: the code
// object PATH in place of obj/NAME.co, and, with `base`, that each takes the address of the word 0 as its one
// argument. So run the kernels of `kernels.hip` as the compiler of DTK makes them (`build.sh` puts them in obj/hip.co)
// beside the listings, with the same words at the start and the same lines of the model.
//
// The memory is one allocation of 5 GiB of which the first 4 GiB-aligned address is the word 0 of the model. A
// process gets another address each time, which is why the code objects are made in this one.
#include <hip/hip_runtime.h>
#include <algorithm>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <map>
#include <string>
#include <vector>

#define CHECK(x) do { hipError_t e = (x); if (e != hipSuccess) { \
  printf("error: %s at line %d\n", hipGetErrorString(e), __LINE__); return 1; } } while (0)

static const size_t SIZE = (size_t)5 << 30;
static const size_t WINDOW = 1 << 20;  // the words the kernels of the model reach: below 2 ^ 18
static const uintptr_t LOW = 0xFFFFFFFFull;

typedef std::vector<std::pair<unsigned, unsigned>> Words;

static bool parse(const char* s, Words& out) {
  if (!strcmp(s, "-")) return true;
  const char* p = s;
  while (*p) {
    char* e;
    unsigned long k = strtoul(p, &e, 0);
    if (*e != '=') return false;
    unsigned long v = strtoul(e + 1, &e, 0);
    out.push_back({(unsigned)k, (unsigned)v});
    p = *e == ',' ? e + 1 : e;
  }
  return true;
}

static std::string show(const std::vector<unsigned>& h) {
  std::string s = "[";
  char t[16];
  for (size_t i = 0; i < h.size(); i++) { snprintf(t, sizeof t, "%s%u", i ? ", " : "", h[i]); s += t; }
  return s + "]";
}

// A line cut to 160 signs, for a probe, whose report is long.
static std::string brief(const std::string& s) {
  return s.size() <= 160 ? s : s.substr(0, 157) + "...";
}

// Splits `s` on `|`, and takes spaces off each piece.
static std::vector<std::string> alternatives(const std::string& s) {
  std::vector<std::string> out;
  size_t i = 0;
  while (true) {
    size_t j = s.find('|', i);
    std::string p = s.substr(i, j == std::string::npos ? j : j - i);
    p.erase(0, p.find_first_not_of(" \t"));
    p.erase(p.find_last_not_of(" \t") + 1);
    if (!p.empty()) out.push_back(p);
    if (j == std::string::npos) break;
    i = j + 1;
  }
  return out;
}

static bool listed(const std::string& line, const std::vector<std::string>& allowed) {
  for (auto& a : allowed) if (a == line) return true;
  return false;
}

static bool tally(const std::map<std::string, long>& seen, const std::vector<std::string>& allowed) {
  if (allowed.empty()) {
    for (auto& e : seen) printf("    %s x %ld\n", brief(e.first).c_str(), e.second);
    return true;
  }
  bool within = true;
  for (auto& e : seen) {
    bool ok = listed(e.first, allowed);
    within = within && ok;
    printf("    %s x %ld %s\n", brief(e.first).c_str(), e.second, ok ? "within" : "OUTSIDE");
  }
  for (auto& a : allowed) if (!seen.count(a)) printf("    %s was not seen\n", a.c_str());
  return within;
}

struct Mem {  // the memory of the model
  uintptr_t base = 0;
  void* ptr = nullptr;
};

static int launch(hipFunction_t fn, int g, int b, Mem& m, const Words& init, bool keep, bool arg, hipFunction_t after,
                  int ag, int ab) {
  if (!keep) CHECK(hipMemset((void*)m.base, 0, WINDOW));  // `keep`: no kernel of the runtime comes before this one
  for (auto& kv : init) {
    unsigned v = kv.second;
    CHECK(hipMemcpyHtoD((void*)(m.base + 4 * (size_t)kv.first), &v, 4));
  }
  if (after) {  // right before the kernel, with nothing between
    CHECK(hipModuleLaunchKernel(after, ag, 1, 1, ab, 1, 1, 0, nullptr, nullptr, nullptr));
    CHECK(hipDeviceSynchronize());
  }
  void* base = (void*)m.base;
  void* args[] = {&base};  // `arg`: the kernel's one argument is the address of the word 0
  void** params = arg ? args : nullptr;
  // The header of DTK has the stream before the parameters.
  CHECK(hipModuleLaunchKernel(fn, g, 1, 1, b, 1, 1, 0, nullptr, params, nullptr));
  CHECK(hipDeviceSynchronize());
  return 0;
}

// The code object is `path`, or, where `path` is `-`, obj/NAME.co.
static bool load(const char* path, const char* name, const char* kernel, hipModule_t& mod, hipFunction_t& fn) {
  std::string co = !strcmp(path, "-") ? std::string("obj/") + name + ".co" : path;
  hipError_t e = hipModuleLoad(&mod, co.c_str());
  if (e != hipSuccess) { printf("error: %s: %s at line %d\n", co.c_str(), hipGetErrorString(e), __LINE__); return false; }
  e = hipModuleGetFunction(&fn, mod, kernel);
  if (e != hipSuccess) { printf("error: %s in %s: %s\n", kernel, co.c_str(), hipGetErrorString(e)); return false; }
  return true;
}

// What the kernel left: 0 where the model allows it, 2 where it does not, 1 on an error. Right before each launch,
// once the words at the start are in place, the kernel `after` is launched over AG x AB, with nothing between.
static int run(const char* name, const char* kernel, const char* code, bool arg, int g, int b, const Words& init,
               bool keep, const char* after, int ag, int ab, unsigned from, unsigned count, int repeat,
               const std::vector<std::string>& allowed, Mem& m) {
  hipModule_t mod; hipFunction_t fn;
  if (!load(code, name, kernel, mod, fn)) return 1;
  hipModule_t amod = nullptr; hipFunction_t afn = nullptr;
  if (*after && !load("-", after, after, amod, afn)) return 1;
  std::vector<unsigned> h(count);
  std::map<std::string, long> seen;
  for (int r = 0; r < repeat; r++) {
    if (launch(fn, g, b, m, init, keep, arg, amod ? afn : nullptr, ag, ab)) return 1;
    CHECK(hipMemcpy(h.data(), (void*)(m.base + 4 * (size_t)from), 4 * (size_t)count, hipMemcpyDeviceToHost));
    seen[show(h)]++;
    if (r == 0) {
      char path[300];
      snprintf(path, sizeof path, "out/%s.txt", name);
      FILE* o = fopen(path, "w");
      if (!o) { perror(path); return 1; }
      for (unsigned x : h) fprintf(o, "%u\n", x);
      fclose(o);
    }
  }
  bool within = tally(seen, allowed);
  printf("%s: %s%s\n", name, seen.size() == 1 ? brief(seen.begin()->first).c_str() : "",
         allowed.empty() ? "" : (within ? " within" : " OUTSIDE"));
  CHECK(hipModuleUnload(mod));
  if (amod) CHECK(hipModuleUnload(amod));
  return allowed.empty() || within ? 0 : 2;
}

static int batch(int argc, char** argv) {
  void* p = nullptr;
  CHECK(hipMalloc(&p, SIZE));
  Mem m;
  m.base = ((uintptr_t)p + LOW) & ~LOW;
  if (m.base + WINDOW > (uintptr_t)p + SIZE) { printf("the allocation holds no 4 GiB-aligned window\n"); return 3; }
  char ev[64];
  snprintf(ev, sizeof ev, "DCU_HIGH=0x%llx", (unsigned long long)(m.base >> 32));
  putenv(strdup(ev));
  int rc = system(argv[2]);
  if (rc != 0) { printf("the build failed: %d\n", rc); return 4; }
  // The code objects hold the address they were made for. One of a process before would make the card fault.
  unsigned long long built = 0;
  FILE* hf = fopen("obj/high", "r");
  bool have = hf && fscanf(hf, "%llx", &built) == 1;
  if (hf) fclose(hf);
  if (!have || built != (m.base >> 32)) {
    printf("obj/high says %s, and the words of the model are at 0x%llx: the build makes the code objects for the"
           " address of this process alone\n", have ? "another address" : "nothing",
           (unsigned long long)(m.base >> 32));
    CHECK(hipFree(p));
    return 5;
  }
  std::map<std::string, std::pair<int, int>> grids;  // the kernels run: their grid and their block
  int bad = 0, outside = 0, n = 0;
  for (int a = 3; a < argc; a++) {
    FILE* f = fopen(argv[a], "r");
    if (!f) { perror(argv[a]); CHECK(hipFree(p)); return 2; }
    printf("== %s\n", argv[a]);
    std::string code = "-";  // the code object of the kernels of this file: their own
    bool arg = false;
    char line[4096];
    while (fgets(line, sizeof line, f)) {
      char* s = line;
      while (*s == ' ' || *s == '\t') s++;
      if (*s == '\n' || *s == '#' || !*s) continue;
      char* nl = strchr(s, '\n'); if (nl) *nl = 0;
      // A line `code PATH [base]` says where the kernels of the lines after it are, until another such line: `-` is
      // obj/NAME.co, the kernel's own; `base`, that the kernel takes the address of the word 0 as its argument.
      if (!strncmp(s, "code ", 5)) {
        char path[256], how[64] = "noargs";
        if (sscanf(s, "code %255s %63s", path, how) < 1 || strcmp(how, "noargs") && strcmp(how, "base")) {
          printf("code PATH [base]\n");
          bad++;
          continue;
        }
        code = path;
        arg = !strcmp(how, "base");
        continue;
      }
      char name[256], kernel[256], init[2048];
      int g, b;
      unsigned from, rpt = 1, count = 0;
      int got = sscanf(s, "%255s %255s %d %d %2047s %u %u %u", name, kernel, &g, &b, init, &from, &rpt, &count);
      if (got < 6) { printf("%s: N K G B INIT F [R [C]]\n", name); bad++; continue; }
      if (got < 8) count = 0;
      // The next line may say what the model allows, which also gives the count of the words for a listing.
      std::vector<std::string> allowed;
      long pos = ftell(f);
      char next[4096];
      if (fgets(next, sizeof next, f) && !strncmp(next, "expect", 6)) {
        char* eol = strchr(next, '\n'); if (eol) *eol = 0;
        allowed = alternatives(next + 6);
        if (!count) count = (unsigned)(std::count(allowed[0].begin(), allowed[0].end(), ',') + 1);
      } else {
        fseek(f, pos, SEEK_SET);
      }
      if (!count) { printf("%s: no count of words\n", name); bad++; continue; }
      // INIT may begin with what comes before the launch: `keep:` or `after:NAME:`, then the words, or alone.
      const char* list = init;
      bool keep = !strcmp(init, "keep") || !strncmp(init, "keep:", 5);
      if (keep) list = init[4] ? init + 5 : "-";
      char after[256] = "";
      int ag = 0, ab = 0;
      if (!keep && !strncmp(init, "after:", 6)) {
        const char* end = strchr(init + 6, ':');
        if (!end || end == init + 6) {
          printf("%s: INIT begins `after:` and names no kernel\n", name);
          bad++;
          continue;
        }
        snprintf(after, end - init - 5, "%s", init + 6);
        list = end + 1;
        auto it = grids.find(after);
        if (it == grids.end()) { printf("%s: after: %s has no line before\n", name, after); bad++; continue; }
        ag = it->second.first;
        ab = it->second.second;
      }
      Words w;
      if (!parse(list, w)) {
        printf("%s: INIT is index=value apart by commas, or `-` for none, with `keep:` or `after:NAME:` before\n",
               name);
        bad++;
        continue;
      }
      n++;
      grids[name] = {g, b};
      int r = run(name, kernel, code.c_str(), arg, g, b, w, keep, after, ag, ab, from, count, (int)rpt, allowed, m);
      if (r == 1) bad++; else if (r == 2) outside++;
    }
    fclose(f);
  }
  CHECK(hipFree(p));
  printf("%d kernel(s) run, %d in error, %d outside what the model allows\n", n, bad, outside);
  return bad || outside ? 1 : 0;
}


int main(int argc, char** argv) {
  setvbuf(stdout, nullptr, _IOLBF, 0);  // a fault on the card may end the process: what was printed stays
  if (argc == 2 && !strcmp(argv[1], "addr")) {
    void* p = nullptr;
    CHECK(hipMalloc(&p, SIZE));
    uintptr_t base = ((uintptr_t)p + LOW) & ~LOW;
    printf("ptr %llx base %llx high %llx\n", (unsigned long long)(uintptr_t)p, (unsigned long long)base,
           (unsigned long long)(base >> 32));
    CHECK(hipFree(p));
    return 0;
  }
  if (argc == 4 && !strcmp(argv[1], "load")) {
    hipModule_t mod; hipFunction_t fn;
    hipError_t e = hipModuleLoad(&mod, argv[2]);
    printf("load %s: %s\n", argv[2], hipGetErrorString(e));
    if (e != hipSuccess) return 1;
    e = hipModuleGetFunction(&fn, mod, argv[3]);
    printf("kernel %s: %s\n", argv[3], hipGetErrorString(e));
    return e == hipSuccess ? 0 : 1;
  }
  if (argc >= 4 && !strcmp(argv[1], "batch")) return batch(argc, argv);
  printf("usage: runner addr | runner load FILE KERNEL | runner batch BUILD FILE...\n");
  return 2;
}
