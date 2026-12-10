// 상단 수동 갱신의 진행 표시, 결과와 재실행을 검증한다.
import {act,fireEvent,render,screen,waitFor,within} from '@testing-library/react';
import {expect,it,vi} from 'vitest';
import App from '../../src/App';
import type {Daemon,DaemonRefreshResult,ProjectGitState} from '../../src/contracts';
import type {KnowledgeApi} from '../../src/knowledge/api';
import type {HistoryPoint,ProjectRefreshReview} from '../../src/knowledge/contracts';
import {dashboardFixture,knowledgeFixture} from './knowledge-fixture';

vi.mock('echarts/core',()=>({
 use:()=>{},
 init:()=>({setOption:()=>{},resize:()=>{},dispose:()=>{},on:()=>{}}),
}));

function deferred<T>(){
 let resolve!:(value:T)=>void;
 const promise=new Promise<T>(done=>{resolve=done;});
 return {promise,resolve};
}

it('shows cache publication wait only for the active reference request',async()=>{
 const api=dashboardFixture();
 const references=deferred<{sources:unknown[]}>();
 const listeners=new Set<(payload:unknown)=>void>();
 vi.mocked(api.subscribe).mockImplementation(async(name,listener)=>{
  if(name==='reference-cache-wait')listeners.add(listener);
  return ()=>{listeners.delete(listener);};
 });
 let requestId:string|undefined;
 const {api:knowledge}=knowledgeFixture({execute:async<T,>(command:string,_args?:Record<string,unknown>,correlation?:string)=>{
  if(command==='begin_project_refresh')return {sources:[],runId:'current'} as T;
  if(command==='finish_project_refresh_references'){
   requestId=correlation;
   return references.promise as Promise<T>;
  }
  return {projects:[]} as T;
 }});
 render(<App api={api} knowledge={knowledge}/>);
 fireEvent.click(await screen.findByRole('button',{name:'지금 확인'}));
 await waitFor(()=>expect(requestId).toEqual(expect.any(String)));
 const stage=screen.getByText('참고 자료 확인').closest('li')!;
 const notify=(id:string,sourceId:string,waiting:boolean)=>act(()=>{
  for(const listener of listeners)listener({requestId:id,sourceId,waiting});
 });
 notify('previous','nas',true);
 expect(within(stage).queryByText('참고 자료 저장 대기')).not.toBeInTheDocument();
 notify(requestId!,'nas',true);
 notify(requestId!,'local',true);
 notify(requestId!,'nas',false);
 expect(within(stage).getByText('참고 자료 저장 대기')).toBeVisible();
 notify(requestId!,'local',false);
 expect(within(stage).queryByText('참고 자료 저장 대기')).not.toBeInTheDocument();
 await act(async()=>{references.resolve({sources:[]});});
 await waitFor(()=>expect(within(stage).getByText('완료')).toBeVisible());
 expect(listeners.size).toBe(0);
});

it('continues a bounded reference scan using only the pending source',async()=>{
 const api=dashboardFixture();
 const phases:Record<string,unknown>[]=[];
 const reviewedProjectIds:unknown[]=[];
 const [{id:projectId}]=(await api.snapshot()).projects;
 const {api:knowledge}=knowledgeFixture({execute:async<T,>(command:string,args?:Record<string,unknown>)=>{
  if(command==='begin_project_refresh')return {sources:[],runId:'current'} as T;
  if(command==='finish_project_refresh_references'){
   phases.push(args??{});
   const pending=phases.length===1;
   return {sources:[{sourceId:'handover',name:'공용 인수인계',projectIds:pending?[projectId]:[],state:'online',continuationPending:pending}]} as T;
  }
  if(command==='project_refresh_changes')reviewedProjectIds.push(args?.projectIds);
  return {projects:[]} as T;
 }});
 render(<App api={api} knowledge={knowledge}/>);
 fireEvent.click(await screen.findByRole('button',{name:'지금 확인'}));
 const resume=await screen.findByRole('button',{name:'공용 인수인계 이어서 확인'});
 await waitFor(()=>expect(resume).toBeEnabled());
 fireEvent.click(resume);
 await waitFor(()=>expect(phases).toEqual([{runId:'current'},{sourceIds:['handover']}]));
 await waitFor(()=>expect(resume).not.toBeInTheDocument());
 await waitFor(()=>expect(reviewedProjectIds).toEqual([[projectId],[projectId]]));
});

it('loads the dashboard once at startup and waits for a manual refresh',async()=>{
 vi.useFakeTimers();
 try{
  const api=dashboardFixture();
  const {api:knowledge}=knowledgeFixture({execute:async<T,>()=>({sources:[],projects:[]}) as T});
  const execute=vi.spyOn(knowledge,'execute');
  await act(async()=>{render(<App api={api} knowledge={knowledge}/>);});
  expect(api.snapshot).toHaveBeenCalledTimes(1);

  await act(async()=>{await vi.advanceTimersByTimeAsync(15_000);});
  expect(api.snapshot).toHaveBeenCalledTimes(1);
  expect(api.refresh).not.toHaveBeenCalled();
  expect(execute).not.toHaveBeenCalled();

  await act(async()=>{fireEvent.click(screen.getByRole('button',{name:'지금 확인'}));});
  expect(api.snapshot).toHaveBeenCalledTimes(2);
  expect(api.refresh).toHaveBeenCalledTimes(1);
  expect(execute).toHaveBeenCalledWith('begin_project_refresh',{projectId:null});
 }finally{
  vi.useRealTimers();
 }
});

it('shows progress until project sources finish and starts a new check after completion',async()=>{
 const api=dashboardFixture();
 const scan=deferred<{sources:unknown[]}>();
 const execute:KnowledgeApi['execute']=async<T,>(command:string)=>{
  if(command==='begin_project_refresh')return {...await scan.promise,runId:'run'} as T;
  if(command==='finish_project_refresh_references')return {sources:[]} as T;
  if(command==='project_refresh_changes')return {projects:[]} as T;
  throw new Error(command);
 };
 render(<App api={api} knowledge={knowledgeFixture({execute}).api}/>);
 const project=await screen.findByRole('button',{name:'샘플 프로젝트 일별 진행현황 보기'});
 const button=screen.getByRole('button',{name:'지금 확인'});
 fireEvent.click(button);
 expect(screen.getByText(/갱신 중 ·/)).toBeVisible();
 expect(button).toBeDisabled();
 fireEvent.click(button);
 expect(api.refresh).toHaveBeenCalledTimes(1);
 expect(project).toBeVisible();
 await act(async()=>{scan.resolve({sources:[]});});
 expect(await screen.findByText(/확인 완료/)).toBeVisible();
 expect(button).toBeEnabled();
 fireEvent.click(button);
 expect(api.refresh).toHaveBeenCalledTimes(2);
 await screen.findByText(/확인 완료/);
});

it('publishes project counts before the daemon and Git finish, then reports their results separately',async()=>{
 const api=dashboardFixture();
 const first=await api.snapshot();
 const [project]=first.projects;
 const earlier:Daemon={id:'A',name:'A',transportState:'unknown',activityState:'unknown',latencyMs:null,
  checkedAt:null,lastActivityAt:null,reason:'',plan:[]};
 const healthy:Daemon={...earlier,transportState:'healthy',activityState:'idle',latencyMs:20,checkedAt:first.now};
 const initial={...first,daemons:[earlier],projects:[{...project,total:3,reportedComplete:1}]};
 const updated={...initial,projects:[{...initial.projects[0],reportedComplete:2}]};
 const daemon=deferred<DaemonRefreshResult>();
 const git=deferred<ProjectGitState>();
 const scan=deferred<{sources:unknown[];observationId:string}>();
 const writeRefreshLog=vi.fn<NonNullable<typeof api.writeRefreshLog>>(async()=>{});
 api.writeRefreshLog=writeRefreshLog;
 api.checkProjectGit=vi.fn(()=>git.promise);
 vi.mocked(api.refresh).mockImplementation(()=>daemon.promise);
 vi.mocked(api.snapshot).mockResolvedValueOnce(initial).mockResolvedValue(updated);
 const execute:KnowledgeApi['execute']=async<T,>(command:string,args?:Record<string,unknown>)=>{
  if(command==='begin_project_refresh')return {...await scan.promise,runId:'run'} as T;
  if(command==='sync_project_progress'){
   expect(args?.observationId).toBe('document-observation');
   return {projects:[{projectId:project.id,updatedTasks:1,appliedDocuments:1}]} as T;
  }
  if(command==='finish_project_refresh_references')return {sources:[]} as T;
  if(command==='project_refresh_changes')return {projects:[]} as T;
  throw new Error(command);
 };
 render(<App api={api} knowledge={knowledgeFixture({execute}).api}/>);
 const row=await screen.findByRole('button',{name:'샘플 프로젝트 일별 진행현황 보기'});
 const refresh=screen.getByRole('button',{name:'지금 확인'});
 fireEvent.click(refresh);
 const running=screen.getByRole('region',{name:'새로고침 진행 상태'});
 expect(within(running).getByRole('status')).toHaveTextContent('0/6 처리');
 expect(within(row).getByText('완료 보고 1')).toBeVisible();

 await act(async()=>{scan.resolve({sources:[{sourceId:'official',projectIds:[project.id],state:'online'}],observationId:'document-observation'});});
 expect(await within(row).findByText('완료 보고 2')).toBeVisible();
 expect(within(running).getByText('자동 반영 1건')).toBeVisible();
 expect(within(running).getByRole('status')).toHaveTextContent('4/6 처리');
 expect(within(running).getByText('데몬 조회').closest('li')).toHaveTextContent('진행 중');
 expect(within(running).getByText('Git 조회').closest('li')).toHaveTextContent('진행 중');
 fireEvent.click(refresh);
 expect(api.refresh).toHaveBeenCalledTimes(1);

 await act(async()=>{daemon.resolve({pollState:'completed',daemonIssues:[],daemonView:{registryRevision:first.registryRevision,daemons:[healthy]}});});
 const operations=screen.getByRole('region',{name:'데몬·근태 요약'});
 expect(within(operations).getByText('응답 정상')).toBeVisible();
 expect(within(running).getByRole('status')).toHaveTextContent('5/6 처리');
 expect(refresh).toBeDisabled();

 await act(async()=>{git.resolve({state:'ready',checkedAt:first.now,remote:{state:'failed',checkedAt:first.now,detail:'원격 서버 시간 초과'}});});
 const result=await screen.findByRole('region',{name:'새로고침 결과'});
 expect(within(result).getByRole('status')).toHaveTextContent('6/6 처리');
 expect(within(result).getByText('Git 조회').closest('li')).toHaveTextContent('확인 필요');
 expect(within(result).getByText('원격 서버 시간 초과')).toBeVisible();
 expect(within(row).getByText('완료 보고 2')).toBeVisible();
 expect(refresh).toBeEnabled();
 expect(writeRefreshLog).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({
  runId:'run',screenReadyMs:expect.any(Number),observationId:'document-observation',stages:expect.arrayContaining([
   {id:'screen',status:'completed',elapsedMs:expect.any(Number)},
   {id:'git',status:'warning',elapsedMs:expect.any(Number)},
  ]),
 }));
});

it('keeps the dashboard’s newer freshness assessment after a slow document check',async()=>{
 const api=dashboardFixture();
 const initial=await api.snapshot();
 const fresh:Daemon={id:'A',name:'A',transportState:'healthy',activityState:'idle',latencyMs:20,
  checkedAt:initial.now,lastActivityAt:null,reason:'',plan:[],freshness:'fresh'};
 const unobserved:Daemon={...fresh,transportState:'unknown',checkedAt:null,freshness:'unavailable'};
 const stale:Daemon={...fresh,transportState:'unknown',freshness:'stale'};
 const scan=deferred<{sources:unknown[]}>();
 vi.mocked(api.snapshot).mockResolvedValueOnce({...initial,daemons:[unobserved]})
  .mockResolvedValue({...initial,now:'2026-11-18T11:00:20+09:00',daemons:[stale]});
 vi.mocked(api.refresh).mockResolvedValue({pollState:'completed',daemonIssues:[],
  daemonView:{registryRevision:initial.registryRevision,daemons:[fresh]}});
 const execute:KnowledgeApi['execute']=async<T,>(command:string)=>{
  if(command==='begin_project_refresh')return {...await scan.promise,runId:'run'} as T;
  if(command==='finish_project_refresh_references')return {sources:[]} as T;
  if(command==='project_refresh_changes')return {projects:[]} as T;
  throw new Error(command);
 };
 render(<App api={api} knowledge={knowledgeFixture({execute}).api}/>);
 const operations=await screen.findByRole('region',{name:'데몬·근태 요약'});
 fireEvent.click(screen.getByRole('button',{name:'지금 확인'}));
 expect(await within(operations).findByText('응답 정상')).toBeVisible();
 await act(async()=>{scan.resolve({sources:[]});});
 await screen.findByRole('region',{name:'새로고침 결과'});
 expect(within(operations).queryByText('응답 정상')).not.toBeInTheDocument();
});

it('commits the new project cards before starting reference collection and retains them on a cache warning',async()=>{
 const api=dashboardFixture();
 const writeRefreshLog=vi.fn(async()=>{});
 api.writeRefreshLog=writeRefreshLog;
 const first=await api.snapshot();
 const [project]=first.projects;
 const initial={...first,projects:[{...project,total:3,reportedComplete:1}]};
 const latest={...first,projects:[{...project,total:3,reportedComplete:2}]};
 const references=deferred<{sources:unknown[]}>();
 vi.mocked(api.snapshot).mockResolvedValueOnce(initial).mockResolvedValue(latest);
 const collect=vi.fn(async()=>{
  const row=screen.getByRole('button',{name:'샘플 프로젝트 일별 진행현황 보기'});
  expect(within(row).getByText('완료 보고 2')).toBeVisible();
  return references.promise;
 });
 const execute:KnowledgeApi['execute']=async<T,>(command:string,args?:Record<string,unknown>)=>{
  if(command==='begin_project_refresh')return {sources:[],runId:'run',observationId:'observation'} as T;
  if(command==='sync_project_progress')return {projects:[{projectId:project.id,updatedTasks:1,appliedDocuments:1}]} as T;
  if(command==='finish_project_refresh_references'){
   expect(args).toEqual({runId:'run'});
   return await collect() as T;
  }
  if(command==='project_refresh_changes')return {projects:[]} as T;
  throw new Error(command);
 };
 render(<App api={api} knowledge={knowledgeFixture({execute}).api}/>);
 const row=await screen.findByRole('button',{name:'샘플 프로젝트 일별 진행현황 보기'});
 fireEvent.click(screen.getByRole('button',{name:'지금 확인'}));
 await waitFor(()=>expect(collect).toHaveBeenCalledTimes(1));
 const running=screen.getByRole('region',{name:'새로고침 진행 상태'});
 expect(within(running).getByText('참고 자료 확인').closest('li')).toHaveTextContent('진행 중');
 expect(within(running).getByText('프로젝트 화면 갱신').closest('li')).toHaveTextContent('완료');
 expect(within(running).getByText('자동 반영 1건')).toBeVisible();
 await act(async()=>{references.resolve({sources:[{
  sourceId:'shared',name:'공용 인수인계',scope:'global',location:'local',projectIds:[project.id],state:'error',
  cacheQuota:{usedBytes:264241152,requiredAdditionalBytes:8388608,limitBytes:268435456,reclaimedBytes:2097152},
 }]});});
 const result=await screen.findByRole('region',{name:'새로고침 결과'});
 fireEvent.click(within(result).getByText(/공용 인수인계.*관련 프로젝트 1개/));
 expect(within(result).getByText(/사용.*252 MiB.*추가 필요.*8 MiB.*한도.*256 MiB.*회수.*2 MiB/)).toBeVisible();
 expect(within(result).getByText('자동 반영 1건')).toBeVisible();
 expect(within(row).getByText('완료 보고 2')).toBeVisible();
 expect(writeRefreshLog).toHaveBeenCalledWith(expect.objectContaining({
  entries:expect.arrayContaining([expect.objectContaining({
   category:'documents',phase:'references',source:expect.objectContaining({sourceId:'shared'}),
  })]),
 }));
});

it('refreshes a healthy project while keeping the last good counts for a failed project',async()=>{
 const api=dashboardFixture();
 const first=await api.snapshot();
 const p=first.projects[0];
 first.projects=[
  {...p,total:3,reportedComplete:1},
  {...p,id:'other',name:'두 번째 프로젝트',total:5,reportedComplete:2},
 ];
 const later={...first,projects:[
  {...first.projects[0],reportedComplete:2},
  {...first.projects[1],total:0,reportedComplete:0,sourceErrors:['상태 파일을 읽지 못했습니다.']},
 ]};
 vi.mocked(api.snapshot).mockResolvedValueOnce(first).mockResolvedValue(later);
 const execute:KnowledgeApi['execute']=async<T,>(command:string)=>{
  if(command==='begin_project_refresh')return {sources:[],runId:'run'} as T;
  if(command==='finish_project_refresh_references')return {sources:[{sourceId:'nas',projectIds:['other'],state:'timeout',reason:'NAS 시간 초과'}]} as T;
  if(command==='project_refresh_changes')return {projects:[]} as T;
  throw new Error(command);
 };
 render(<App api={api} knowledge={knowledgeFixture({execute}).api}/>);
 const updated=await screen.findByRole('button',{name:'샘플 프로젝트 일별 진행현황 보기'});
 const retained=screen.getByRole('button',{name:'두 번째 프로젝트 일별 진행현황 보기'});
 fireEvent.click(screen.getByRole('button',{name:'지금 확인'}));
 const summary=await screen.findByRole('region',{name:'새로고침 결과'});
 expect(within(summary).getByRole('status')).toHaveTextContent('일부 확인 필요');
 expect(within(summary).getByText('수치 갱신')).toBeVisible();
 expect(within(summary).getByText('읽기 실패')).toBeVisible();
 expect(within(summary).getByText(/NAS 시간 초과/)).toBeVisible();
 expect(within(updated).getByText('완료 보고 2')).toBeVisible();
 expect(within(retained).getByText('완료 2 / 5개')).toBeVisible();
 expect(within(updated).getByText('66%')).toBeVisible();
 expect(within(retained).getByText('40%')).toBeVisible();
 expect(within(retained).getByText('마지막 확인값')).toBeVisible();
});

it('reports a source check delay instead of completing a refresh when all projects are waiting',async()=>{
 const api=dashboardFixture();
 const first=await api.snapshot();
 const p=first.projects[0];
 first.projects=[p,{...p,id:'other',name:'두 번째 프로젝트'}];
 const execute:KnowledgeApi['execute']=async<T,>(command:string)=>{
  if(command==='begin_project_refresh')return {sources:[],runId:'run'} as T;
  if(command==='finish_project_refresh_references')return {sources:[{sourceId:'local',projectIds:[p.id,'other'],state:'delayed',reason:'다른 문서 확인이 진행 중입니다.'}]} as T;
  if(command==='project_refresh_changes')return {projects:[]} as T;
  throw new Error(command);
 };
 render(<App api={api} knowledge={knowledgeFixture({execute}).api}/>);
 await screen.findByRole('button',{name:'샘플 프로젝트 일별 진행현황 보기'});
 fireEvent.click(screen.getByRole('button',{name:'지금 확인'}));
 const summary=await screen.findByRole('region',{name:'새로고침 결과'});
 expect(within(summary).getByRole('status')).toHaveTextContent('원본 확인 지연 · 2개 프로젝트');
 expect(within(summary).getByRole('status')).not.toHaveTextContent('확인 완료');
});

const documents:ProjectRefreshReview['documents']=[{
 versionId:'ref-v1',documentId:'ref',sourceId:'official',path:'worklog.md',sha256:'hash',bytes:18,
 capturedAt:'2026-11-18T11:00:00+09:00',kind:'dailyLog',
}];

it.each([false,true])('opens an official review during reference collection (expired observation: %s)',async expired=>{
 const api=dashboardFixture();
 const references=deferred<{sources:unknown[]}>();
 const reads=vi.fn(async(args?:Record<string,unknown>)=>{
  if(expired&&args?.observationId)throw new Error('official_observation_expired');
  return {projects:[{projectId:'p',mode:'legacy',documents:[{...documents[0],isBasisSource:true}]}]};
 });
 const execute:KnowledgeApi['execute']=async<T,>(command:string,args?:Record<string,unknown>)=>{
  if(command==='begin_project_refresh')return {runId:'run',observationId:'observed',sources:[]} as T;
  if(command==='sync_project_progress')return {projects:[{projectId:'p',updatedTasks:0,appliedDocuments:0,basisResults:[
   {basisId:'basis',name:'공식 기준',sourceIds:['official'],status:'review'},
  ]}]} as T;
  if(command==='finish_project_refresh_references')return await references.promise as T;
  if(command==='project_refresh_changes')return await reads(args) as T;
  throw new Error(command);
 };
 render(<App api={api} knowledge={knowledgeFixture({execute}).api}/>);
 await screen.findByRole('button',{name:'샘플 프로젝트 일별 진행현황 보기'});
 fireEvent.click(screen.getByRole('button',{name:'지금 확인'}));
 const review=await screen.findByRole('button',{name:'공식 기준 변경 검토'});
 expect(reads).not.toHaveBeenCalled();
 expect(review).toBeEnabled();
 fireEvent.click(review);
 expect(await screen.findByRole('heading',{name:'갱신 자료 1개'})).toBeVisible();
 expect(reads).toHaveBeenNthCalledWith(1,{projectIds:['p'],observationId:'observed'});
 if(expired)expect(reads).toHaveBeenNthCalledWith(2,{projectIds:['p']});
 expect(screen.getByRole('region',{name:'새로고침 진행 상태'})).toBeVisible();
 await act(async()=>{references.resolve({sources:[]});});
 await screen.findByRole('region',{name:'새로고침 결과'});
});

it('retries only the reference list after a lookup error and keeps the dashboard stage successful',async()=>{
 const api=dashboardFixture();
 const requests:string[]=[];
 const reads=vi.fn().mockRejectedValueOnce(new Error('자료 인덱스 잠금'))
  .mockResolvedValueOnce({projects:[{projectId:'p',mode:'legacy',documents}]});
 const execute:KnowledgeApi['execute']=async<T,>(command:string)=>{
  requests.push(command);
  if(command==='begin_project_refresh')return {runId:'run',sources:[]} as T;
  if(command==='finish_project_refresh_references')return {sources:[]} as T;
  if(command==='project_refresh_changes')return await reads() as T;
  throw new Error(command);
 };
 render(<App api={api} knowledge={knowledgeFixture({execute}).api}/>);
 await screen.findByRole('button',{name:'샘플 프로젝트 일별 진행현황 보기'});
 fireEvent.click(screen.getByRole('button',{name:'지금 확인'}));
 let result=await screen.findByRole('region',{name:'새로고침 결과'});
 expect(within(result).getByText('프로젝트 화면 갱신').closest('li')).toHaveTextContent('완료');
 expect(within(result).getByText('참고 자료 확인').closest('li')).toHaveTextContent('확인 필요');
 expect(within(result).getByText('참고 자료 조회 실패. 자료 인덱스 잠금')).toBeVisible();
 fireEvent.click(within(result).getByRole('button',{name:'참고 자료 목록 다시 조회'}));
 result=await screen.findByRole('region',{name:'새로고침 결과'});
 expect(within(result).queryByText(/자료 인덱스 잠금/)).not.toBeInTheDocument();
 expect(within(result).getByText('참고 자료 1건')).toBeVisible();
 expect(requests).toEqual(['begin_project_refresh','finish_project_refresh_references','project_refresh_changes','project_refresh_changes']);
 expect(api.snapshot).toHaveBeenCalledTimes(2);
});

it('groups shared collection problems and retries the selected source without rerunning Git or daemon checks',async()=>{
 const api=dashboardFixture();
 const snapshot=await api.snapshot();
 const project=snapshot.projects[0];
 snapshot.projects=[project,{...project,id:'other',name:'두 번째 프로젝트'}];
 const checkGit=vi.fn(async()=>({state:'ready' as const,checkedAt:snapshot.now,remote:{state:'ok' as const,checkedAt:snapshot.now,ref:'origin/main',head:'dcdb670a123456'}}));
 api.checkProjectGit=checkGit;
 const requests:unknown[][]=[];
 const execute:KnowledgeApi['execute']=async<T,>(command:string,args?:Record<string,unknown>)=>{
  requests.push([command,args]);
  if(command==='begin_project_refresh')return {sources:[],runId:'run'} as T;
  if(command==='finish_project_refresh_references'){
   const shared={sourceId:'shared',name:'공용 인수인계',scope:'global',location:'local',projectIds:[project.id,'other']};
   return args?.sourceIds
    ?{sources:[{...shared,state:'online',problems:[]}]} as T
    :{sources:[{...shared,state:'partial',problemCount:6,problemCounts:{fileLimit:5,depthLimit:1},problems:[
     {code:'fileLimit',path:'draft/profile.json',actualBytes:3_145_728,limitBytes:2_097_152},
     {code:'fileLimit',path:'draft/second.json'},
     {code:'fileLimit',path:'draft/third.json'},
     {code:'fileLimit',path:'draft/fourth.json'},
    ]},
      {sourceId:'records',name:'프로젝트 참고 자료',scope:'project',location:'nas',projectIds:['other'],state:'offline',problems:[{code:'offline'}]}]} as T;
  }
  if(command==='sync_project_progress'||command==='project_refresh_changes')return {projects:[]} as T;
  throw new Error(command);
 };
 const knowledge=knowledgeFixture({execute});
 knowledge.setConfig({revision:1,nasIntervalSec:30,localIntervalSec:5,sources:[{
  sourceId:'shared',scope:'global',projectId:null,location:'local',root:'C:/work/handovers',roles:['handover'],enabled:true,
 }]});
 render(<App api={api} knowledge={knowledge.api}/>);
 await screen.findByRole('button',{name:'샘플 프로젝트 일별 진행현황 보기'});
 fireEvent.click(screen.getByRole('button',{name:'지금 확인'}));
 let summary=await screen.findByRole('region',{name:'새로고침 결과'});
 expect(within(summary).getAllByText(/공용 인수인계.*관련 프로젝트 2개/)).toHaveLength(1);
 expect(within(summary).queryByText('읽기 실패')).not.toBeInTheDocument();
 fireEvent.click(within(summary).getByText(/공용 인수인계.*관련 프로젝트 2개/));
 const firstPath=within(summary).getByText('draft/profile.json');
 expect(firstPath).toBeVisible();
 const retry=within(summary).getByRole('button',{name:'공용 인수인계 소스 다시 확인'});
 const settings=within(summary).getByRole('button',{name:'공용 인수인계 소스 설정'});
 expect(retry.compareDocumentPosition(firstPath)).toBe(Node.DOCUMENT_POSITION_FOLLOWING);
 expect(settings.compareDocumentPosition(firstPath)).toBe(Node.DOCUMENT_POSITION_FOLLOWING);
 expect(within(summary).getByText('draft/third.json')).toBeVisible();
 expect(within(summary).getByText('draft/fourth.json')).not.toBeVisible();
 fireEvent.click(within(summary).getByText('경로 1개 더 보기'));
 expect(within(summary).getByText('draft/fourth.json')).toBeVisible();
 expect(within(summary).getByText(/3 MiB.*2 MiB/)).toBeVisible();
 expect(within(summary).getByText('파일 크기 한도 초과 · 5건')).toBeVisible();
 expect(within(summary).getByText('폴더 깊이 한도 초과 · 1건')).toBeVisible();
 expect(within(summary).getByText('상세 표시 외 2건')).toBeVisible();
 expect(within(summary).getAllByText(/원격 Git 확인/)).toHaveLength(2);
 fireEvent.click(retry);
 summary=await screen.findByRole('region',{name:'새로고침 결과'});
 expect(within(summary).getByRole('status')).toHaveTextContent('1/1 처리');
 expect(within(summary).queryByText('데몬 조회')).not.toBeInTheDocument();
 expect(within(summary).queryByText(/공용 인수인계/)).not.toBeInTheDocument();
 expect(within(summary).getByText(/프로젝트 참고 자료/)).toBeVisible();
 expect(within(summary).getAllByText(/원격 Git 확인/)).toHaveLength(2);
 expect(requests).toContainEqual(['finish_project_refresh_references',{sourceIds:['shared']}]);
 expect(requests.filter(([command])=>command==='begin_project_refresh')).toHaveLength(1);
 expect(requests.some(([command])=>command==='sync_project_progress')).toBe(false);
 expect(api.refresh).toHaveBeenCalledTimes(1);
 expect(checkGit).toHaveBeenCalledTimes(2);
 fireEvent.click(screen.getByRole('button',{name:'지금 확인'}));
 const shared=await screen.findByText(/공용 인수인계.*관련 프로젝트 2개/);
 fireEvent.click(shared);
 fireEvent.click(screen.getByRole('button',{name:'공용 인수인계 소스 설정'}));
 expect(await screen.findByRole('heading',{name:'문서 연결 수정'})).toBeVisible();
 expect(screen.getByRole('textbox',{name:'문서 폴더 경로'})).toHaveValue('C:/work/handovers');
});

it('passes official observations for partial sources and retries only the blocked basis sources',async()=>{
 const api=dashboardFixture();
 const snapshot=await api.snapshot();
 const project=snapshot.projects[0];
 const requests:unknown[][]=[];
 const basis={basisId:'tracker',name:'공식 주차표',sourceIds:['official','ledger']};
 let lookup=0;
 const execute:KnowledgeApi['execute']=async<T,>(command:string,args?:Record<string,unknown>)=>{
  requests.push([command,args]);
  if(command==='begin_project_refresh'){
   lookup++;
   return {runId:lookup===1?'run':undefined,observationId:lookup===1?'first':lookup===2?'second':'third',historyError:lookup===1?'기록 저장 오류':undefined,sources:[{
    sourceId:'official',projectIds:[project.id],state:lookup===3?'online':'partial',problems:[{code:'missingFile',path:'CURRENT.md',official:true}],
   }]} as T;
  }
  if(command==='finish_project_refresh_references')return {sources:[{sourceId:'official',projectIds:[project.id],state:'partial',problems:[{code:'invalidUtf8',path:'draft.txt'}]}]} as T;
  if(command==='sync_project_progress')return {projects:[{projectId:project.id,updatedTasks:0,appliedDocuments:0,basisResults:[{
   ...basis,status:args?.observationId==='third'?'confirmed':'failed',reason:'파일을 찾을 수 없습니다.',
   retainedVersions:[{versionId:'bound-v1',sha256:'abcdef123456789',capturedAt:snapshot.now,path:'current.md'}],
  }]}]} as T;
  if(command==='project_refresh_changes')return {projects:[]} as T;
  throw new Error(command);
 };
 render(<App api={api} knowledge={knowledgeFixture({execute}).api}/>);
 await screen.findByRole('button',{name:'샘플 프로젝트 일별 진행현황 보기'});
 fireEvent.click(screen.getByRole('button',{name:'지금 확인'}));
 let summary=await screen.findByRole('region',{name:'새로고침 결과'});
 expect(within(summary).getByText(/공식 주차표.*공식 원문 확인 실패/)).toBeVisible();
 expect(within(summary).getByText(/진행 이력 기록 실패.*기록 저장 오류/)).toBeVisible();
 expect(within(summary).queryByText(/문서 폴더 확인 실패/)).not.toBeInTheDocument();
 fireEvent.click(within(summary).getByText('마지막 반영 원문 1개'));
 expect(within(summary).getByText('abcdef123456')).toBeVisible();
 expect(requests).toContainEqual(['sync_project_progress',{projectId:null,successfulSourceIds:[],observationId:'first'}]);
 fireEvent.click(within(summary).getByRole('button',{name:'공식 주차표 원문 다시 확인'}));
 summary=await screen.findByRole('region',{name:'새로고침 결과'});
 expect(within(summary).getByText('CURRENT.md')).toBeVisible();
 expect(within(summary).getByText('등록된 공식 원문을 찾을 수 없습니다.')).toBeVisible();
 expect(within(summary).getAllByText(/official.*수집 일부 실패/)).toHaveLength(1);
 fireEvent.click(within(summary).getByRole('button',{name:'공식 주차표 원문 다시 확인'}));
 summary=await screen.findByRole('region',{name:'새로고침 결과'});
 expect(within(summary).queryByText(/공식 원문 확인 실패/)).not.toBeInTheDocument();
 expect(within(summary).getByText(/official.*수집 일부 실패/)).toBeVisible();
 expect(requests).toContainEqual(['begin_project_refresh',{projectId:project.id,sourceIds:['official','ledger'],basisId:'tracker'}]);
});

it('automatically applies online documents before fetching the dashboard, reference documents, and chart',async()=>{
 const api=dashboardFixture();
 const snapshot=await api.snapshot();
 const project=snapshot.projects[0];
 project.total=3;
 project.reportedComplete=1;
 const updated={...snapshot,projects:[{...project,reportedComplete:2}]};
 const sync=deferred<{projects:{projectId:string;updatedTasks:number;appliedDocuments:number}[]}>();
 const syncProgress=vi.fn(async()=>await sync.promise);
 const requests:string[]=[];
 let applied=false;
 vi.mocked(api.snapshot).mockImplementation(async()=>{
  requests.push('dashboard');
  return applied?updated:snapshot;
 });
 const history=vi.fn<KnowledgeApi['history']>(async (projectId,basisId,from,through)=>{
  requests.push('history');
  return {projectId,basisId,from,through,points:[],dailyPoints:[],workEntries:[]};
 });
 const execute:KnowledgeApi['execute']=async<T,>(command:string,args?:Record<string,unknown>)=>{
  if(command==='begin_project_refresh')return {runId:'run',observationId:'official-observation',sources:[
   {sourceId:'official',projectIds:[project.id],state:'online'},
  ]} as T;
  if(command==='finish_project_refresh_references')return {sources:[{sourceId:'nas',projectIds:[project.id],state:'timeout'}]} as T;
  if(command==='sync_project_progress'){
   expect(args).toEqual({projectId:null,successfulSourceIds:['official'],observationId:'official-observation'});
   requests.push('sync');
   return await syncProgress() as T;
  }
  if(command==='project_refresh_changes'){
   requests.push('references');
   return {projects:[{projectId:project.id,mode:'legacy',documents}]} as T;
  }
  throw new Error(command);
 };
 render(<App api={api} knowledge={knowledgeFixture({execute,history}).api}/>);
 const overview=await screen.findByRole('button',{name:'샘플 프로젝트 일별 진행현황 보기'});
 await waitFor(()=>expect(history).toHaveBeenCalledExactlyOnceWith(project.id,'legacy','2026-10-20','2026-11-18'));
 requests.length=0;
 const button=screen.getByRole('button',{name:'지금 확인'});
 fireEvent.click(button);
 await waitFor(()=>expect(syncProgress).toHaveBeenCalledTimes(1));
 expect(requests).toEqual(['sync']);
 expect(screen.getByText('진행률 반영').closest('li')).toHaveTextContent('진행 중');
 expect(button).toBeDisabled();
 expect(within(overview).getByText('완료 보고 1')).toBeVisible();
 await act(async()=>{
  applied=true;
  sync.resolve({projects:[{projectId:project.id,updatedTasks:1,appliedDocuments:1}]});
 });
 const summary=await screen.findByRole('region',{name:'새로고침 결과'});
 expect(within(summary).getByText('자동 반영 1건')).toBeVisible();
 expect(within(summary).getByText('참고 자료 1건')).toBeVisible();
 expect(screen.getByRole('button',{name:'샘플 프로젝트 자료 보기'})).toBeVisible();
 expect(within(overview).getByText('완료 보고 2')).toBeVisible();
 await waitFor(()=>expect(requests).toHaveLength(4));
 expect(requests[0]).toBe('sync');
 expect(requests[1]).toBe('dashboard');
 expect(requests.slice(2)).toEqual(expect.arrayContaining(['history','references']));
 expect(api.history).not.toHaveBeenCalled();
});

it.each(['legacy','managed'] as const)('refreshes Git and source data from the %s chart for the selected project',async mode=>{
 const api=dashboardFixture();
 const snapshot=await api.snapshot();
 snapshot.now=new Date(2026,10,18,9).toISOString();
 const basisId=mode==='managed'?'official':'legacy';
 const basisVersion=mode==='managed'?1:0;
 const project={...snapshot.projects[0],progressMode:mode,progressBasisId:mode==='managed'?basisId:undefined,progressBasisVersion:basisVersion,total:3,reportedComplete:1};
 snapshot.projects=[project,{...project,id:'other',name:'두 번째 프로젝트'}];
 const scan=deferred<{sources:unknown[]}>();
 const requests:unknown[][]=[];
 let complete=1;
 const execute:KnowledgeApi['execute']=async<T,>(command:string,args?:Record<string,unknown>)=>{
  requests.push([command,args]);
  if(command==='begin_project_refresh')return {...await scan.promise,runId:'run',observationId:'observation'} as T;
  if(command==='sync_project_progress'){
   complete=2;
   project.reportedComplete=complete;
   return {projects:[{projectId:args?.projectId,updatedTasks:1,appliedDocuments:1}]} as T;
  }
  if(command==='finish_project_refresh_references')return {sources:[]} as T;
  if(command==='project_refresh_changes')return {projects:[]} as T;
  throw new Error(command);
 };
 const checkGit=vi.fn(async()=>({state:'ready' as const,checkedAt:snapshot.now,remote:{state:'ok' as const,checkedAt:snapshot.now,ref:'origin/main',head:'dcdb670a123456'}}));
 api.checkProjectGit=checkGit;
 const history=vi.fn<KnowledgeApi['history']>(async(projectId,requestedBasis,from,through)=>{
  const point:HistoryPoint={date:through,basisVersion,counts:{total:3,verified:0,reportedComplete:complete,inProgress:0,blocked:0},origin:'observed',coverage:mode==='managed'?'complete':'legacyUnknown',capturedAt:snapshot.now,sourceSpans:[]};
  return {projectId,basisId:requestedBasis,from,through,workEntries:[],points:[point],dailyPoints:[{...point,segmentId:basisId}]};
 });
 const knowledge=knowledgeFixture({execute,history}).api;
 render(<App api={api} knowledge={knowledge}/>);
 const panel=within(await screen.findByRole('region',{name:'프로젝트 일별 진행현황'}));
 const button=await panel.findByRole('button',{name:'일별 차트 새로고침'});
 await waitFor(()=>expect(history).toHaveBeenCalledExactlyOnceWith(project.id,basisId,'2026-10-20','2026-11-18'));
 fireEvent.click(button);
 expect(button).toBeDisabled();
 expect(requests).toContainEqual(['begin_project_refresh',{projectId:project.id}]);
 await waitFor(()=>expect(checkGit).toHaveBeenCalledExactlyOnceWith(project.id,true));
 expect(api.refresh).not.toHaveBeenCalled();
 await act(async()=>{scan.resolve({sources:[{sourceId:'official',projectIds:[project.id],state:'online'}]});});
 expect(requests).toContainEqual(['sync_project_progress',{projectId:project.id,successfulSourceIds:['official'],observationId:'observation'}]);
 const result=await screen.findByRole('region',{name:'새로고침 결과'});
 expect(within(result).getByText('원격 Git 확인 · origin/main dcdb670')).toBeVisible();
 expect(within(result).queryByText('두 번째 프로젝트')).not.toBeInTheDocument();
 expect(button).toBeEnabled();
 await waitFor(()=>expect(history).toHaveBeenCalledTimes(2));
 expect(history).toHaveBeenLastCalledWith(project.id,basisId,'2026-10-20','2026-11-18');
 expect(api.history).not.toHaveBeenCalled();
 const comparison=within(panel.getByRole('region',{name:'선택한 날짜 진행 수치'}));
 expect(comparison.getByText('2',{selector:'dd'})).toBeVisible();
});

it('retains progress and reference documents after a project sync error and a retry error',async()=>{
 const api=dashboardFixture();
 const snapshot=await api.snapshot();
 const project=snapshot.projects[0];
 project.total=3;
 project.reportedComplete=1;
 const requests:unknown[][]=[];
 const execute:KnowledgeApi['execute']=async<T,>(command:string,args?:Record<string,unknown>)=>{
  requests.push([command,args]);
  if(command==='begin_project_refresh')return {runId:'run',observationId:'observation',sources:[{sourceId:'official',projectIds:[project.id],state:'online'}]} as T;
  if(command==='sync_project_progress'){
   if(args?.projectId)throw new Error('일시적 연결 실패');
   return {projects:[{projectId:project.id,updatedTasks:0,appliedDocuments:0,error:'문서 연결 충돌'}]} as T;
  }
  if(command==='finish_project_refresh_references')return {sources:[]} as T;
  if(command==='project_refresh_changes')return {projects:[{projectId:project.id,mode:'legacy',documents}]} as T;
  throw new Error(command);
 };
 render(<App api={api} knowledge={knowledgeFixture({execute}).api}/>);
 const overview=await screen.findByRole('button',{name:'샘플 프로젝트 일별 진행현황 보기'});
 fireEvent.click(screen.getByRole('button',{name:'지금 확인'}));
 expect(await screen.findByText(/진행률 자동 반영 실패.*문서 연결 충돌/)).toBeVisible();
 expect(within(overview).getByText('완료 보고 1')).toBeVisible();
 expect(await screen.findByRole('button',{name:'샘플 프로젝트 자료 보기'})).toBeVisible();
 fireEvent.click(screen.getByRole('button',{name:'샘플 프로젝트 다시 확인'}));
 expect(await screen.findByText(/진행률 자동 반영 실패.*일시적 연결 실패/)).toBeVisible();
 expect(requests).toContainEqual(['sync_project_progress',{projectId:project.id,successfulSourceIds:['official'],observationId:'observation'}]);
 expect(within(overview).getByText('완료 보고 1')).toBeVisible();
 expect(screen.getByRole('button',{name:'샘플 프로젝트 자료 보기'})).toBeVisible();
});

it('keeps document refresh read only when previewing the workspace',async()=>{
 const api=dashboardFixture();
 const requests:unknown[][]=[];
 const execute:KnowledgeApi['execute']=async<T,>(command:string,args?:Record<string,unknown>)=>{
  requests.push([command,args]);
  return {projects:[]} as T;
 };
 render(<App api={api} knowledge={knowledgeFixture({execute,readonlyPreview:true}).api}/>);
 await screen.findByRole('button',{name:'샘플 프로젝트 일별 진행현황 보기'});
 fireEvent.click(screen.getByRole('button',{name:'지금 확인'}));
 expect(await screen.findByText(/읽기 전용 미리보기/)).toBeVisible();
 expect(requests).toEqual([['project_refresh_changes',{projectIds:['p']}]]);
});


it('records current technical failures and pending changes, including a review-only refresh',async()=>{
 const api=dashboardFixture();
 const snapshot=await api.snapshot();
 const {id:projectId,name}=snapshot.projects[0];
 const writeRefreshLog=vi.fn(async()=>{});
 const loggingApi={...api,writeRefreshLog,checkProjectGit:vi.fn()
  .mockResolvedValueOnce({state:'ready',checkedAt:snapshot.now,remote:{state:'failed',checkedAt:snapshot.now,ref:'origin/main',detail:'원격 연결 실패'}})
  .mockResolvedValue({state:'ready',checkedAt:snapshot.now,remote:{state:'unconfigured',checkedAt:snapshot.now}})};
 vi.mocked(api.refresh).mockResolvedValueOnce({pollState:'completed',daemonIssues:[{category:'daemon',state:'unknown',daemonId:'A',message:'프록시 연결 실패'}]});
 let failed=true;
 let needsReview=true;
 const source={sourceId:'shared',name:'공용 인수인계',scope:'global',location:'nas',projectIds:[projectId],state:'partial',problems:[{code:'invalidUtf8',path:'handover.md'}]};
 const execute:KnowledgeApi['execute']=async<T,>(command:string)=>{
  if(command==='begin_project_refresh')return {runId:'run',observationId:'run',sources:failed?[{sourceId:'pending',state:'delayed',projectIds:[projectId]}]:[]} as T;
  if(command==='finish_project_refresh_references')return {sources:failed?[source]:[]} as T;
  if(command==='sync_project_progress')return {projects:[{projectId,updatedTasks:0,appliedDocuments:0,basisResults:[
   {basisId:'official',sourceIds:['shared'],status:failed?'failed':'confirmed',reason:'원문 확인 실패'},
   {basisId:'review',name:'현장 수락 체크리스트',sourceIds:['shared'],status:needsReview?'review':'confirmed',reason:'공식 원문의 변경을 검토해 주세요.'},
  ]}]} as T;
  if(command==='project_refresh_changes')return {projects:[]} as T;
  throw new Error(command);
 };
 render(<App api={loggingApi} knowledge={knowledgeFixture({execute}).api}/>);
 await screen.findByRole('button',{name:name+' 일별 진행현황 보기'});
 const refresh=screen.getByRole('button',{name:'지금 확인'});
 fireEvent.click(refresh);
 await waitFor(()=>expect(writeRefreshLog).toHaveBeenCalledTimes(1));
 expect(writeRefreshLog).toHaveBeenCalledWith(expect.objectContaining({observationId:'run',entries:expect.arrayContaining([
  {category:'daemon',state:'unknown',daemonId:'A',message:'프록시 연결 실패'},
  {category:'documents',phase:'references',state:'partial',source},
  expect.objectContaining({category:'documents',state:'delayed',source:expect.objectContaining({sourceId:'pending'})}),
  expect.objectContaining({category:'git',state:'failed',projectId,ref:'origin/main',message:'원격 연결 실패'}),
  expect.objectContaining({category:'progress',state:'failed',projectId,basisId:'official',message:'원문 확인 실패'}),
 ])}));
 const pendingReview={category:'progress',state:'review',projectId,projectName:name,basisId:'review',
  basisName:'현장 수락 체크리스트',sourceIds:['shared'],message:'공식 원문의 변경을 검토해 주세요.'};
 const [report]=writeRefreshLog.mock.calls[0] as unknown as [{entries:unknown[]}];
 expect(report.entries).toContainEqual(pendingReview);
 expect(report.entries).toHaveLength(6);

 failed=false;
 fireEvent.click(refresh);
 await waitFor(()=>expect(api.refresh).toHaveBeenCalledTimes(2));
 await waitFor(()=>expect(refresh).toBeEnabled());
 expect(writeRefreshLog).toHaveBeenCalledTimes(2);
 expect(writeRefreshLog).toHaveBeenLastCalledWith(expect.objectContaining({entries:[pendingReview]}));

 needsReview=false;
 fireEvent.click(refresh);
 await waitFor(()=>expect(api.refresh).toHaveBeenCalledTimes(3));
 await waitFor(()=>expect(refresh).toBeEnabled());
 expect(writeRefreshLog).toHaveBeenCalledTimes(3);
 expect(writeRefreshLog).toHaveBeenLastCalledWith(expect.objectContaining({entries:[],stages:expect.arrayContaining([
  {id:'screen',status:'completed',elapsedMs:expect.any(Number)},
 ])}));
});
