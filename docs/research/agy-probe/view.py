import json,sys,os
L=sys.argv[1] if len(sys.argv)>1 else 'log'
skip=int(sys.argv[2]) if len(sys.argv)>2 else 0
COMMON={"artifactDirectoryPath","cwd","hookEventName","lastUserInput","modelName","transcriptPath","workspacePaths"}
ev=[]
for l in open(f'{L}/hooks.jsonl'):
    d=json.loads(l); p=d['payload'] or {}
    q={k:v for k,v in p.items() if k not in COMMON}
    for k in('conversationId','rootConversationId'):
        if k in q: q[k]=q[k][:8]
    ev.append((d['ts'],'HOOK '+d['event'],json.dumps(q)[:900]))
prev={}
if os.path.exists(f'{L}/status.jsonl'):
  for l in open(f'{L}/status.jsonl'):
    try: d=json.loads(l)
    except Exception: continue
    p=dict(d['payload']); p.pop('quota',None)
    cw=p.pop('context_window',None)
    if cw: p['ctx_used']=cw.get('total_input_tokens')
    delta={k:v for k,v in p.items() if prev.get(k)!=v}
    gone=[k for k in prev if k not in p]
    ev.append((d['ts'],'STATUS',json.dumps(delta)[:700]+(f' GONE={gone}' if gone else '')))
    prev=p
ev.sort()
t0=ev[0][0] if ev else 0
for t,k,s in ev[skip:]: print(f'+{t-t0:7.2f} {k} {s}')
