// 상단 수동 갱신의 진행 표시, 결과와 재실행을 검증한다.
import {act,fireEvent,render,screen,waitFor,within} from '@testing-library/react';
import {expect,it,vi} from 'vitest';
import App from '../../src/App';
import type {KnowledgeApi} from '../../src/knowledge/api';
import type {ProgressBasis,ProjectRefreshReview} from '../../src/knowledge/contracts';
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
  expect(execute).toHaveBeenCalledWith('refresh_project_sources',{projectId:null});
 }finally{
  vi.useRealTimers();
 }
});

it('shows progress until project sources finish and starts a new check after completion',async()=>{
 const api=dashboardFixture();
 const scan=deferred<{sources:unknown[]}>();
 const execute:KnowledgeApi['execute']=async<T,>(command:string)=>{
  if(command==='refresh_project_sources')return await scan.promise as T;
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
  if(command==='refresh_project_sources')return {sources:[{sourceId:'nas',projectIds:['other'],state:'timeout',reason:'NAS 시간 초과'}]} as T;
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
  if(command==='refresh_project_sources')return {sources:[{sourceId:'local',projectIds:[p.id,'other'],state:'delayed',reason:'다른 문서 확인이 진행 중입니다.'}]} as T;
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
 vi.mocked(api.history).mockImplementation(async monitorId=>{
  requests.push('history');
  return {monitorId,points:[],progress:[],dailyProgress:[]};
 });
 const execute:KnowledgeApi['execute']=async<T,>(command:string,args?:Record<string,unknown>)=>{
  if(command==='refresh_project_sources')return {sources:[
   {sourceId:'official',projectIds:[project.id],state:'online'},
   {sourceId:'nas',projectIds:[project.id],state:'timeout'},
  ]} as T;
  if(command==='sync_project_progress'){
   expect(args).toEqual({projectId:null,successfulSourceIds:['official']});
   requests.push('sync');
   return await syncProgress() as T;
  }
  if(command==='project_refresh_changes'){
   requests.push('references');
   return {projects:[{projectId:project.id,mode:'legacy',documents}]} as T;
  }
  throw new Error(command);
 };
 render(<App api={api} knowledge={knowledgeFixture({execute}).api}/>);
 const overview=await screen.findByRole('button',{name:'샘플 프로젝트 일별 진행현황 보기'});
 await waitFor(()=>expect(api.history).toHaveBeenCalled());
 requests.length=0;
 const button=screen.getByRole('button',{name:'지금 확인'});
 fireEvent.click(button);
 await waitFor(()=>expect(syncProgress).toHaveBeenCalledTimes(1));
 expect(requests).toEqual(['sync']);
 expect(screen.getByText(/진행률을 자동 반영하고 있습니다/)).toBeVisible();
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
 expect(requests.slice(1,3)).toEqual(expect.arrayContaining(['dashboard','references']));
 expect(requests[3]).toBe('history');
});

it.each(['legacy','managed'] as const)('refreshes Git and source data from the %s chart for the selected project',async mode=>{
 const api=dashboardFixture();
 const snapshot=await api.snapshot();
 const project={...snapshot.projects[0],progressMode:mode,total:3,reportedComplete:1};
 snapshot.projects=[project,{...project,id:'other',name:'두 번째 프로젝트'}];
 const sample=knowledgeFixture();
 const progress=await sample.api.progress(project.id);
 const basis:ProgressBasis={basisId:'official',projectId:project.id,version:1,kind:'feature',name:'공식 진행 기준',tasks:[],authoritativeSourceIds:[],sourceVersionIds:[]};
 const scan=deferred<{sources:unknown[]}>();
 const requests:unknown[][]=[];
 let complete=1;
 const execute:KnowledgeApi['execute']=async<T,>(command:string,args?:Record<string,unknown>)=>{
  requests.push([command,args]);
  if(command==='refresh_project_sources')return await scan.promise as T;
  if(command==='sync_project_progress'){
   complete=2;
   project.reportedComplete=complete;
   return {projects:[{projectId:args?.projectId,updatedTasks:1,appliedDocuments:1}]} as T;
  }
  if(command==='project_refresh_changes')return {projects:[]} as T;
  throw new Error(command);
 };
 const checkGit=vi.fn(async()=>({state:'ready' as const,checkedAt:snapshot.now,remote:{state:'ok' as const,checkedAt:snapshot.now,ref:'origin/main',head:'dcdb670a123456'}}));
 api.checkProjectGit=checkGit;
 vi.mocked(api.history).mockImplementation(async monitorId=>({monitorId,points:[],progress:[],dailyProgress:[{
  date:'2026-11-18',at:snapshot.now,projectId:project.id,total:3,verified:0,reportedComplete:complete,
 }]}));
 const history=vi.fn(async(projectId:string,basisId:string,from:string,through:string)=>({projectId,basisId,from,through,workEntries:[],points:[{
  date:through,basisVersion:1,counts:{total:3,verified:0,reportedComplete:complete,inProgress:0,blocked:0},origin:'observed' as const,coverage:'complete',capturedAt:snapshot.now,sourceSpans:[],
 }]}));
 const knowledge=knowledgeFixture({execute,history,progress:vi.fn(async()=>mode==='managed'?{...progress,mode,basis,bases:[basis]}:progress)}).api;
 render(<App api={api} knowledge={knowledge}/>);
 const panel=within(await screen.findByRole('region',{name:'프로젝트 일별 진행현황'}));
 const button=await panel.findByRole('button',{name:mode==='managed'?'기준별 차트 새로고침':'일별 차트 새로고침'});
 const readHistory=mode==='managed'?history:api.history;
 await waitFor(()=>expect(readHistory).toHaveBeenCalledTimes(1));
 fireEvent.click(button);
 expect(button).toBeDisabled();
 expect(requests).toContainEqual(['refresh_project_sources',{projectId:project.id}]);
 await waitFor(()=>expect(checkGit).toHaveBeenCalledExactlyOnceWith(project.id,true));
 expect(api.refresh).not.toHaveBeenCalled();
 await act(async()=>{scan.resolve({sources:[{sourceId:'official',projectIds:[project.id],state:'online'}]});});
 expect(requests).toContainEqual(['sync_project_progress',{projectId:project.id,successfulSourceIds:['official']}]);
 const result=await screen.findByRole('region',{name:'새로고침 결과'});
 expect(within(result).getByText('원격 Git 확인 · origin/main dcdb670')).toBeVisible();
 expect(within(result).queryByText('두 번째 프로젝트')).not.toBeInTheDocument();
 expect(button).toBeEnabled();
 await waitFor(()=>expect(readHistory).toHaveBeenCalledTimes(2));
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
  if(command==='refresh_project_sources')return {sources:[{sourceId:'official',projectIds:[project.id],state:'online'}]} as T;
  if(command==='sync_project_progress'){
   if(args?.projectId)throw new Error('일시적 연결 실패');
   return {projects:[{projectId:project.id,updatedTasks:0,appliedDocuments:0,error:'문서 연결 충돌'}]} as T;
  }
  if(command==='project_refresh_changes')return {projects:[{projectId:project.id,mode:'legacy',documents}]} as T;
  throw new Error(command);
 };
 render(<App api={api} knowledge={knowledgeFixture({execute}).api}/>);
 const overview=await screen.findByRole('button',{name:'샘플 프로젝트 일별 진행현황 보기'});
 fireEvent.click(screen.getByRole('button',{name:'지금 확인'}));
 expect(await screen.findByText(/진행률 자동 반영 실패.*문서 연결 충돌/)).toBeVisible();
 expect(within(overview).getByText('완료 보고 1')).toBeVisible();
 expect(screen.getByRole('button',{name:'샘플 프로젝트 자료 보기'})).toBeVisible();
 fireEvent.click(screen.getByRole('button',{name:'샘플 프로젝트 다시 확인'}));
 expect(await screen.findByText(/진행률 자동 반영 실패.*일시적 연결 실패/)).toBeVisible();
 expect(requests).toContainEqual(['sync_project_progress',{projectId:project.id,successfulSourceIds:['official']}]);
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
 expect(requests).toEqual([['project_refresh_changes',{projectIds:[]}]]);
});
