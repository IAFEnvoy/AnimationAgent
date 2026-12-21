"""Analyze ONE run only. Standard library, no dependencies."""
import csv, json, math, sys

def read(file):
    with open(file, encoding='utf-8-sig', newline='') as f:
        return list(csv.DictReader(f))

def stats(values):
    x = sorted(map(float, values))
    if not x:
        return None
    if not all(math.isfinite(i) and i >= 0 for i in x):
        raise ValueError('bad measurement')
    return {'n':len(x), **{f'p{q}': x[math.ceil(len(x)*q/100)-1] for q in (50,95,99,100)}}

def analyze(rows, frames):
    if len(rows)<2 or len({r['pid'] for r in rows})!=1:
        raise ValueError('need multiple samples of one PID')
    def delta(key): return float(rows[-1][key])-float(rows[0][key])
    out={'span_ms':delta('elapsed_ms'),'avg_cpu_cores':delta('cpu_ms')/delta('elapsed_ms')}
    for key in ['working_set_bytes','private_bytes','threads','handles']:
        out[key]=stats(r[key] for r in rows)
    if frames is not None:
        t=[float(r['submit_ms']) for r in frames]
        dt=[b-a for a,b in zip(t,t[1:])]
        out['submit_interval_ms']=stats(dt)
        out['over_ms']={k:sum(x>k for x in dt) for k in [20,33.33,50,100]}
        for key in ['ui_ms','input_to_submit_ms']:
            out[key]=stats(r[key] for r in frames if r.get(key))
    return out

if __name__=='__main__':
    print(json.dumps(analyze(read(sys.argv[1]),read(sys.argv[2]) if len(sys.argv)>2 else None),indent=2))
