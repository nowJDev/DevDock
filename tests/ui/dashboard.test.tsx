// 상태의 정직한 표시와 편집·근태 확인 흐름을 검사합니다.
import {StrictMode} from 'react';
import {afterEach,beforeEach,describe,it,expect,vi} from 'vitest';
import {act,fireEvent,render,screen,waitFor,within} from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import App from '../../src/App';
import type {Api,Snapshot,Registry} from '../../src/contracts';

import type {HistoryPoint,ProgressBasis,ProjectHistory} from '../../src/knowledge/contracts';
import {knowledgeApi} from '../../src/knowledge/api';
import {knowledgeFixture} from './knowledge-fixture';

// jsdom에는 Canvas 렌더러가 없어 실제 표와 화면 데이터 흐름만 검사합니다.
vi.mock('echarts/core',()=>({
 use:()=>{},
 init:()=>({setOption:()=>{},resize:()=>{},dispose:()=>{},on:()=>{}}),
}));

function fixture() {
 const settings={schemaVersion:1,revision:1,attendanceEnabled:true,startTime:'08:10',endTime:'08:30',checkoutTime:'17:30',smartoneScript:'',autostartEnabled:false,retentionDays:7};
 const snapshot:Snapshot={now:new Date(2026,10,17,8,15).toISOString(),registryRevision:1,daemons:[{id:'A',name:'A daemon',transportState:'unknown',activityState:'unknown',latencyMs:null,checkedAt:null,lastActivityAt:null,reason:'접근 권한을 확인해 주세요.',plan:[]}],projects:[{id:'p1',name:'DevDock',root:'D:/work/DevDock',total:5,verified:2,reportedComplete:1,inProgress:1,blocked:1,updatedAt:null,currentTask:'트레이 동작 구현',tasks:[]}],attendance:{date:'2026-11-17',state:'unknown',checkInTime:null,checkOutTime:null,lastCode:null,message:'서버 상태를 확인하지 않았습니다.',policy:settings,runs:[]},events:[],settings};
 let registry:Registry={schemaVersion:1,revision:1,projects:[{id:'p1',name:'DevDock',root:'D:/work/DevDock'}],monitors:[{id:'m1',name:'빌드 결과',kind:'structuredStatus',source:'status.json',projectId:'p1',enabled:true}],tasks:[],evidence:[]};
 const listeners=new Map<string,(value:unknown)=>void>();
 const api:Api={snapshot:vi.fn(async()=>snapshot),registry:vi.fn(async()=>registry),history:vi.fn(async()=>({monitorId:'A',points:[],progress:[]})),mutate:vi.fn(async(operation:any,revision)=>{if(revision!==registry.revision)throw new Error('revision conflict');if(operation.action==='remove'){if(operation.entity==='monitor')registry={...registry,revision:registry.revision+1,monitors:registry.monitors.map(m=>m.id===operation.id?{...m,archived:true}:m)};else {registry={...registry,revision:registry.revision+1,projects:registry.projects.map(p=>p.id===operation.id?{...p,archived:true}:p)};snapshot.projects=snapshot.projects.map(p=>p.id===operation.id?{...p,archived:true}:p);}}else if(operation.action==='upsert'){if(operation.entity==='monitor')registry={...registry,revision:registry.revision+1,monitors:registry.monitors.map(m=>m.id===operation.value.id?operation.value:m)};else {registry={...registry,revision:registry.revision+1,projects:registry.projects.map(p=>p.id===operation.value.id?operation.value:p)};snapshot.projects=snapshot.projects.map(p=>p.id===operation.value.id?{...p,...operation.value}:p);}}return registry;}),saveSettings:vi.fn(async()=>({ok:true})),attendance:vi.fn(async()=>({ok:true})),answerCheckin:vi.fn(async()=>({expired:false})),answerCheckout:vi.fn(async()=>({expired:false})),setAutostart:vi.fn(async()=>({ok:true})),refresh:vi.fn(async()=>({ok:true})),subscribe:vi.fn(async(name,callback)=>{listeners.set(name,callback);return()=>listeners.delete(name);})};
 const knowledge=knowledgeFixture().api;
 return {snapshot,api,knowledge,listeners,changeRegistry:()=>{registry={...registry,revision:registry.revision+1};}};
}

function dailyHistory(total:number,projectId='p1',from='2026-10-19',through='2026-11-17'):ProjectHistory {
 const point:HistoryPoint={date:through,basisVersion:0,counts:{total,verified:1,reportedComplete:1,blocked:0},origin:'observed',coverage:'legacyUnknown',capturedAt:through+'T00:15:00+09:00',sourceSpans:[]};
 return {projectId,basisId:'legacy',from,through,workEntries:[],points:[point],dailyPoints:[{...point,segmentId:'legacy'}]};
}

describe('DevDock dashboard',()=>{
 beforeEach(()=>{
  vi.spyOn(knowledgeApi,'history').mockImplementation(knowledgeFixture().api.history);
 });
 afterEach(()=>{
  vi.mocked(knowledgeApi.history).mockRestore();
 });

 it('shows the project introduction and material update time only in the overview row',async()=>{
  const {api,snapshot,listeners}=fixture();
  const project=snapshot.projects[0];
  snapshot.now='2026-11-23T12:48:00+09:00';
  Object.assign(project,{description:'작업 현황을 모아 보는 대시보드',updatedAt:'2026-11-20T10:00:00+09:00',trackingBasis:'공식 작업 원장',sourceCapturedAt:'2026-11-17T08:10:00+09:00',verified:0});
  const user=userEvent.setup();
  render(<App api={api}/>);
  const row=await screen.findByRole('button',{name:'DevDock 일별 진행현황 보기'});
  expect(within(row).getByText('작업 현황을 모아 보는 대시보드')).toBeVisible();
  expect(within(row).getByText('마지막 업데이트:')).toBeVisible();
  expect(within(row).getByText('(3일 2시간 48분 전)')).toBeVisible();
  expect(row.querySelector('time')).toHaveAttribute('datetime','2026-11-20T10:00:00+09:00');
  expect(within(row).queryByText('트레이 동작 구현')).not.toBeInTheDocument();
  expect(within(row).queryByText('공식 작업 원장')).not.toBeInTheDocument();
  expect(within(row).queryByText('검증 근거 미연결')).not.toBeInTheDocument();
  Object.assign(project,{sourceCapturedAt:'2026-11-23T12:49:00+09:00'});
  snapshot.now='2026-11-23T12:49:00+09:00';
  await act(async()=>listeners.get('dashboard-updated')?.(null));
  expect(row.querySelector('time')).toHaveAttribute('datetime','2026-11-20T10:00:00+09:00');
  expect(within(row).getByText('(3일 2시간 49분 전)')).toBeVisible();
  await user.click(screen.getByRole('button',{name:'전체 보기'}));
  const listRow=screen.getByRole('button',{name:'DevDock 상세 열기'});
  expect(within(listRow).getByText('트레이 동작 구현')).toBeVisible();
  expect(within(listRow).getByText('공식 작업 원장')).toBeVisible();
 });
 it('shows recent updates without inferring elapsed time for date-only or future records',async()=>{
  const {api,snapshot}=fixture();
  const [sample]=snapshot.projects;
  snapshot.now='2026-11-23T12:48:00+09:00';
  snapshot.projects=[
   {...sample,updatedAt:'2026-11-23T12:47:42+09:00'},
   {...sample,id:'dated',name:'날짜만 기록',updatedAt:'2026-11-20'},
   {...sample,id:'future',name:'시계 차이',updatedAt:'2026-11-23T12:49:00+09:00'},
  ];
  render(<App api={api}/>);
  const recent=await screen.findByRole('button',{name:'DevDock 일별 진행현황 보기'});
  expect(within(recent).getByText('(방금 전)')).toBeVisible();
  for(const name of ['날짜만 기록','시계 차이']){
   const row=screen.getByRole('button',{name:name+' 일별 진행현황 보기'});
   expect(row.querySelector('time')).not.toBeNull();
   expect(row.querySelector('.project-overview-elapsed')).toBeNull();
  }
 });
 it('shows honest overview placeholders when the introduction and source update are missing',async()=>{
  const {api,snapshot}=fixture();
  snapshot.projects[0].sourceCapturedAt='2026-11-17T08:10:00+09:00';
  render(<App api={api}/>);
  const row=await screen.findByRole('button',{name:'DevDock 일별 진행현황 보기'});
  expect(within(row).getByText('프로젝트 소개 미등록')).toBeVisible();
  expect(within(row).getByText('미확인')).toBeVisible();
  expect(row.querySelector('time')).toBeNull();
 });
 it('shows fresh daemon and attendance status before the chart',async()=>{
  const {api,snapshot}=fixture();
  snapshot.daemons[0]={...snapshot.daemons[0],transportState:'healthy',freshness:'stale'};
  snapshot.daemons.push({...snapshot.daemons[0],id:'B',name:'B daemon',transportState:'slow',freshness:'fresh'});
  snapshot.attendance.checkInTime='08:15';
  render(<App api={api}/>);
  const summary=await screen.findByRole('region',{name:'데몬·근태 요약'});
  expect(summary).toHaveTextContent('A daemon');
  expect(summary).toHaveTextContent('확인 불가');
  expect(summary).toHaveTextContent('B daemon');
  expect(summary).toHaveTextContent('응답 지연');
  expect(summary).toHaveTextContent('출근 08:15');
  expect(summary).toHaveTextContent('퇴근 기록 확인 전');
  const chart=screen.getByRole('region',{name:'프로젝트 일별 진행현황'});
  const projects=screen.getByRole('region',{name:/프로젝트 진행상황/});
  expect(summary.compareDocumentPosition(projects)&Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  expect(projects.compareDocumentPosition(chart)&Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  expect(within(projects).getByRole('button',{name:'DevDock 일일보고'})).toBeVisible();
  expect(screen.getAllByText('A daemon',{exact:true})).toHaveLength(1);
  const daemon=within(summary).getByText('A daemon').closest('details')!;
  await userEvent.click(within(daemon).getByText('A daemon'));
  expect(within(daemon).getByText('접근 권한을 확인해 주세요.')).toBeVisible();
 });

 it('focuses an opened project detail and restores focus to its selected row',async()=>{
  const {api,listeners}=fixture();
  const user=userEvent.setup();
  render(<App api={api}/>);
  await user.click(await screen.findByRole('button',{name:'전체 보기'}));
  await user.click(screen.getByRole('button',{name:'DevDock 상세 열기'}));
  const detail=screen.getByRole('region',{name:'DevDock'});
  const heading=within(detail).getByRole('heading',{name:'DevDock'});
  const row=screen.getByRole('button',{name:'DevDock 상세 열기'});
  expect(row).toHaveAttribute('aria-expanded','true');
  expect(row).toHaveAttribute('aria-controls',detail.id);
  expect(heading).toHaveFocus();
  const close=within(detail).getByRole('button',{name:'상세 닫기'});
  close.focus();
  await act(async()=>{listeners.get('dashboard-updated')!(null);});
  expect(close).toHaveFocus();
  await user.click(close);
  expect(row).toHaveFocus();
  expect(row).toHaveAttribute('aria-expanded','false');
 });
 it('does not label an unobserved daemon as working or healthy',async()=>{
  const {api}=fixture();render(<App api={api}/>);
  expect(await screen.findByText('접근 권한을 확인해 주세요.')).toBeInTheDocument();
  expect(screen.getAllByText('확인 불가').length).toBeGreaterThan(0);
  expect(screen.queryByText('응답 정상')).not.toBeInTheDocument();
 });
 it('separates reported completion from verified completion',async()=>{
  const {api}=fixture();render(<App api={api}/>);
  await screen.findByRole('button',{name:'DevDock 일별 진행현황 보기'});
  expect(screen.getByText('검증 완료 2')).toBeInTheDocument();
  expect(screen.getByText('완료 보고 1')).toBeInTheDocument();
  expect(screen.getByText('완료 3 / 5개')).toBeInTheDocument();
 });
 it('removes a monitor without removing its project',async()=>{
  const {api}=fixture();const user=userEvent.setup();render(<App api={api}/>);
  await screen.findByRole('button',{name:'DevDock 일별 진행현황 보기'});
  await user.click(screen.getByRole('button',{name:'모니터링'}));
  expect(await screen.findByText('빌드 결과')).toBeInTheDocument();
  await user.click(screen.getByRole('button',{name:'빌드 결과 제거'}));
  await user.click(screen.getByRole('button',{name:'항목 제거'}));
  await waitFor(()=>expect(screen.queryByText('빌드 결과')).not.toBeInTheDocument());
  expect(api.mutate).toHaveBeenCalledWith({entity:'monitor',action:'remove',id:'m1'},1);
  expect(api.attendance).not.toHaveBeenCalled();
 });
 it('defaults the checkout prompt to declining and never records on Enter',async()=>{
  const {api,listeners}=fixture();const user=userEvent.setup();render(<App api={api}/>);
  await screen.findByRole('button',{name:'DevDock 일별 진행현황 보기'});
  await waitFor(()=>expect(listeners.has('checkout-prompt')).toBe(true));
  listeners.get('checkout-prompt')!({date:'2026-11-17'});
  const decline=await screen.findByRole('button',{name:'오늘은 안 함'});
  await waitFor(()=>expect(decline).toHaveFocus());
  await user.keyboard('{Enter}');
  await waitFor(()=>expect(api.answerCheckout).toHaveBeenCalledWith(false,'2026-11-17'));
  expect(api.attendance).not.toHaveBeenCalled();
 });
 it('executes check-in only after confirming the event date',async()=>{
  const {api,listeners}=fixture();const user=userEvent.setup();render(<App api={api}/>);
  await screen.findByRole('button',{name:'DevDock 일별 진행현황 보기'});
  await act(async()=>listeners.get('checkin-prompt')?.({date:'2026-11-17'}));
  const dialog=await screen.findByRole('dialog',{name:/스마트원 출근/});
  expect(api.answerCheckin).not.toHaveBeenCalled();
  expect(api.attendance).not.toHaveBeenCalled();
  await user.click(within(dialog).getByRole('button',{name:'실행'}));
  await waitFor(()=>expect(api.answerCheckin).toHaveBeenCalledWith(true,'2026-11-17'));
  expect(api.attendance).not.toHaveBeenCalled();
  expect(api.answerCheckout).not.toHaveBeenCalled();
 });
 it('defaults the check-in prompt to declining on Enter',async()=>{
  const {api,listeners}=fixture();const user=userEvent.setup();render(<App api={api}/>);
  await screen.findByRole('button',{name:'DevDock 일별 진행현황 보기'});
  await act(async()=>listeners.get('checkin-prompt')?.({date:'2026-11-17'}));
  const dialog=await screen.findByRole('dialog',{name:/스마트원 출근/});
  const decline=within(dialog).getByRole('button',{name:'오늘은 안 함'});
  expect(decline).toHaveFocus();
  await user.keyboard('{Enter}');
  await waitFor(()=>expect(api.answerCheckin).toHaveBeenCalledWith(false,'2026-11-17'));
  expect(api.attendance).not.toHaveBeenCalled();
 });
 it('shows an expired check-in answer without success',async()=>{
  const {api,listeners}=fixture();const user=userEvent.setup();
  api.answerCheckin=vi.fn(async()=>({expired:true,date:'2026-11-17',answer:false}));
  render(<App api={api}/>);
  await screen.findByRole('button',{name:'DevDock 일별 진행현황 보기'});
  await act(async()=>listeners.get('checkin-prompt')?.({date:'2026-11-17'}));
  const dialog=await screen.findByRole('dialog',{name:/스마트원 출근/});
  await user.click(within(dialog).getByRole('button',{name:'실행'}));
  expect(await screen.findByText(/2026-11-17 출근 확인이 만료/)).toBeInTheDocument();
  expect(screen.queryByText('출근 실행 결과를 확인해 주세요.')).not.toBeInTheDocument();
 });
 it('queues distinct check-in and checkout prompts and dismisses them in order',async()=>{
  const {api,listeners}=fixture();const user=userEvent.setup();render(<App api={api}/>);
  await screen.findByRole('button',{name:'DevDock 일별 진행현황 보기'});
  await act(async()=>{
   listeners.get('checkin-prompt')?.({date:'2026-11-17'});
   listeners.get('checkout-prompt')?.({date:'2026-11-17'});
   listeners.get('checkin-prompt')?.({date:'2026-11-17'});
   listeners.get('checkin-prompt')?.({date:'2026-11-18'});
  });
  expect(await screen.findByRole('dialog',{name:/스마트원 출근/})).toHaveTextContent('2026-11-17');
  await user.keyboard('{Escape}');
  await waitFor(()=>expect(api.answerCheckin).toHaveBeenCalledWith(false,'2026-11-17'));
  const checkout=await screen.findByRole('dialog',{name:/스마트원 퇴근/});
  expect(within(checkout).getByRole('button',{name:'오늘은 안 함'})).toHaveFocus();
  await user.keyboard('{Enter}');
  await waitFor(()=>expect(api.answerCheckout).toHaveBeenCalledWith(false,'2026-11-17'));
  const nextCheckin=await screen.findByRole('dialog',{name:/스마트원 출근/});
  expect(nextCheckin).toHaveTextContent('2026-11-18');
  await user.click(within(nextCheckin).getByRole('button',{name:'닫기'}));
  await waitFor(()=>expect(api.answerCheckin).toHaveBeenLastCalledWith(false,'2026-11-18'));
  expect(api.answerCheckin).toHaveBeenCalledTimes(2);
  expect(api.attendance).not.toHaveBeenCalled();
 });
 it('waits for the check-in listener and the other three listeners before signaling readiness',async()=>{
  const {api,listeners}=fixture();
  let release!:()=>void;
  const gate=new Promise<void>(resolve=>{release=resolve;});
  const subscribe=api.subscribe;
  api.subscribe=async(name,callback)=>{
   if(name==='checkin-prompt')await gate;
   return subscribe(name,callback);
  };
  api.ready=vi.fn(async()=>{
   expect([...listeners.keys()].sort()).toEqual(['checkin-prompt','checkout-prompt','dashboard-updated','open-settings']);
   listeners.get('checkin-prompt')?.({date:'2026-11-17'});
  });
  render(<App api={api}/>);
  await screen.findByRole('button',{name:'DevDock 일별 진행현황 보기'});
  expect(api.ready).not.toHaveBeenCalled();
  release();
  expect(await screen.findByRole('dialog',{name:/스마트원 출근/})).toBeInTheDocument();
 });
 it('shows both versions of the snapshot’s managed basis in the unified overview chart',async()=>{
  const {api,snapshot,listeners}=fixture();
  Object.assign(snapshot.projects[0],{progressMode:'managed',progressBasisId:'active',progressBasisVersion:2});
  const basis:ProgressBasis={basisId:'nas',projectId:'p1',version:1,kind:'feature',name:'다른 문서 기준',tasks:[],authoritativeSourceIds:[],sourceVersionIds:[]};
  const f=knowledgeFixture();
  const fallback=await f.api.progress('p1');
  const counts={total:118,verified:0,reportedComplete:18,inProgress:40,blocked:0};
  const restored:HistoryPoint={date:'2026-11-16',basisVersion:1,counts,origin:'reconstructed',coverage:'complete',capturedAt:'2026-11-16T12:00:00Z',sourceSpans:[]};
  const observed:HistoryPoint={...restored,date:'2026-11-17',basisVersion:2,counts:{...counts,total:127},origin:'observed',capturedAt:'2026-11-17T12:00:00Z'};
  const overlapping:HistoryPoint={...restored,date:observed.date,counts:{...counts,total:999},capturedAt:observed.capturedAt};
  const knowledge=knowledgeFixture({
   execute:async<T,>(command:string)=>{
    if(command==='begin_project_refresh')return {sources:[],runId:'run'} as T;
    if(command==='finish_project_refresh_references')return {sources:[]} as T;
    if(command==='project_refresh_changes')return {projects:[]} as T;
    throw new Error(command);
   },
   progress:vi.fn(async()=>({...fallback,projectId:'p1',basis,bases:[basis]})),
   history:vi.fn(async(projectId:string,basisId:string,from:string,through:string):Promise<ProjectHistory>=>({
    projectId,basisId,from,through,workEntries:[],points:[restored,overlapping,observed],
    dailyPoints:[{...restored,segmentId:'v1'},{...observed,segmentId:'v2',boundary:'scopeChanged'}],
   })),
  }).api;
  const user=userEvent.setup();render(<App api={api} knowledge={knowledge}/>);
  const panel=within(await screen.findByRole('region',{name:'프로젝트 일별 진행현황'}));
  const period=panel.getByText('기간 변경');
  expect(period.closest('details')).not.toHaveAttribute('open');
  await user.click(period);
  expect(panel.getByRole('combobox',{name:'기준별 차트 기간'})).toHaveValue('30');
  expect(panel.queryByRole('combobox',{name:'차트 진행 기준'})).not.toBeInTheDocument();
  expect(panel.queryByRole('combobox',{name:'차트 기준 버전'})).not.toBeInTheDocument();
  await user.click(await panel.findByText('일별 데이터 표'));
  const table=panel.getByRole('table');
  const restoredRow=within(within(table).getByRole('button',{name:/2026-11-16/}).closest('tr')!);
  expect(restoredRow.getByRole('cell',{name:'118'})).toBeVisible();
  expect(restoredRow.getByRole('cell',{name:/복원/})).toBeVisible();
  expect(restoredRow.getByRole('cell',{name:'v1'})).toBeVisible();
  const observedRow=within(within(table).getByRole('button',{name:/2026-11-17/}).closest('tr')!);
  expect(observedRow.getByRole('cell',{name:'127'})).toBeVisible();
  expect(observedRow.getByRole('cell',{name:'v2'})).toBeVisible();
  expect(within(table).queryByRole('cell',{name:'999'})).not.toBeInTheDocument();
  expect(api.history).not.toHaveBeenCalled();
  expect(knowledge.progress).not.toHaveBeenCalled();
  expect(knowledge.history).toHaveBeenCalledExactlyOnceWith('p1','active','2026-10-19','2026-11-17');
  await act(async()=>{snapshot.now=new Date(2026,10,18,0,15).toISOString();listeners.get('dashboard-updated')!(null);});
  expect(knowledge.history).toHaveBeenCalledTimes(1);
  const chart=panel.getByRole('img',{name:'프로젝트 일별 진행현황 차트'});
  await user.click(panel.getByRole('button',{name:'일별 차트 새로고침'}));
  await waitFor(()=>expect(knowledge.history).toHaveBeenLastCalledWith('p1','active','2026-10-20','2026-11-18'));
  expect(knowledge.history).toHaveBeenCalledTimes(2);
  expect(knowledge.progress).not.toHaveBeenCalled();
  expect(panel.getByRole('img',{name:'프로젝트 일별 진행현황 차트'})).toBe(chart);
  expect(panel.getByRole('table')).toBe(table);
  await user.click(screen.getByRole('button',{name:'전체 보기'}));
  await user.click(screen.getByRole('button',{name:'DevDock 상세 열기'}));
  expect(screen.queryByText('진행 이력을 불러오는 중입니다.')).not.toBeInTheDocument();
  expect(screen.queryByRole('heading',{name:'프로젝트 진행 추이'})).not.toBeInTheDocument();
 });

 it('reads legacy observations even if the project progress view cannot be read',async()=>{
  const {api}=fixture();
  const knowledge=knowledgeFixture({
   progress:vi.fn(async()=>{throw new Error('document offline');}),
   history:vi.fn(async()=>dailyHistory(42)),
  }).api;
  render(<App api={api} knowledge={knowledge}/>);
  const panel=within(await screen.findByRole('region',{name:'프로젝트 일별 진행현황'}));
  expect(await panel.findByRole('img',{name:'프로젝트 일별 진행현황 차트'})).toBeVisible();
  expect(knowledge.history).toHaveBeenCalledExactlyOnceWith('p1','legacy','2026-10-19','2026-11-17');
  expect(knowledge.progress).not.toHaveBeenCalled();
  expect(api.history).not.toHaveBeenCalled();
 });

 it('queries only the selected overview project for seven or thirty days',async()=>{
  const {api,knowledge,snapshot}=fixture();
  snapshot.projects.push({...snapshot.projects[0],id:'p2',name:'보안 점검과 운영 준비 현황'});
  const user=userEvent.setup();render(<App api={api} knowledge={knowledge}/>);
  const panel=await screen.findByRole('region',{name:'프로젝트 일별 진행현황'});
  expect(screen.queryByText('런타임 관측 이력')).not.toBeInTheDocument();
  expect(screen.queryByRole('button',{name:'응답시간'})).not.toBeInTheDocument();
  const project=within(panel).getByRole('combobox',{name:'진행현황 프로젝트'});
  expect(project).toHaveValue('p1');
  await waitFor(()=>expect(knowledge.history).toHaveBeenCalledExactlyOnceWith('p1','legacy','2026-10-19','2026-11-17'));
  await user.selectOptions(project,'p2');
  expect(screen.getByRole('button',{name:'보안 점검과 운영 준비 현황 일별 진행현황 보기',pressed:true})).toBeVisible();
  expect(screen.getByRole('button',{name:'DevDock 일별 진행현황 보기',pressed:false})).toBeVisible();
  await user.click(within(panel).getByText('기간 변경'));
  await user.selectOptions(within(panel).getByRole('combobox',{name:'기준별 차트 기간'}),'7');
  await waitFor(()=>expect(vi.mocked(knowledge.history).mock.calls).toEqual([
   ['p1','legacy','2026-10-19','2026-11-17'],
   ['p2','legacy','2026-10-19','2026-11-17'],
   ['p2','legacy','2026-11-11','2026-11-17'],
  ]));
  expect(api.history).not.toHaveBeenCalled();
 });

 it('distinguishes an overview history failure from an empty history and retries it',async()=>{
  const {api,knowledge}=fixture();
  vi.mocked(knowledge.history).mockRejectedValueOnce(new Error('기록 조회 실패'));
  const user=userEvent.setup();render(<App api={api} knowledge={knowledge}/>);
  const panel=within(await screen.findByRole('region',{name:'프로젝트 일별 진행현황'}));
  expect(await panel.findByRole('alert')).toHaveTextContent('기록 조회 실패');
  expect(panel.queryByText(/기록이 아직 없습니다|아직 기록/)).not.toBeInTheDocument();
  await user.click(panel.getByRole('button',{name:'다시 조회'}));
  await waitFor(()=>expect(panel.queryByRole('alert')).not.toBeInTheDocument());
  expect(await panel.findByText(/기록이 아직 없습니다|아직 기록/)).toBeInTheDocument();
  expect(knowledge.history).toHaveBeenCalledTimes(2);
 });

 it('retains the displayed period, canvas and open table through a failed period change and retry',async()=>{
  const {api,knowledge}=fixture();
  let rejectPeriod!:(reason:Error)=>void;
  vi.mocked(knowledge.history).mockResolvedValueOnce(dailyHistory(30))
   .mockImplementationOnce(()=>new Promise((_resolve,reject)=>{rejectPeriod=reject;}))
   .mockResolvedValueOnce(dailyHistory(7,'p1','2026-11-11'));
  const user=userEvent.setup();
  render(<App api={api} knowledge={knowledge}/>);
  const panel=within(await screen.findByRole('region',{name:'프로젝트 일별 진행현황'}));
  await user.click(await panel.findByText('일별 데이터 표'));
  const chart=panel.getByRole('img',{name:'프로젝트 일별 진행현황 차트'});
  const table=panel.getByRole('table');
  await user.click(panel.getByText('기간 변경'));
  await user.selectOptions(panel.getByRole('combobox',{name:'기준별 차트 기간'}),'7');
  expect(panel.getByRole('status')).toHaveTextContent('2026-10-19 ~ 2026-11-17 표시 중 · 2026-11-11 ~ 2026-11-17 불러오는 중');
  expect(panel.getByRole('img')).toBe(chart);
  expect(within(table).getAllByRole('row')).toHaveLength(31);
  await act(async()=>rejectPeriod(new Error('기간 조회 실패')));
  expect(panel.getByRole('alert')).toHaveTextContent('기간 조회 실패');
  expect(panel.getByRole('img')).toBe(chart);
  expect(within(table).getByRole('cell',{name:'30'})).toBeVisible();
  await user.click(panel.getByRole('button',{name:'다시 조회'}));
  await waitFor(()=>expect(within(table).getAllByRole('row')).toHaveLength(8));
  expect(panel.getByRole('img')).toBe(chart);
  expect(panel.getByRole('table')).toBe(table);
  expect(within(table).getByRole('cell',{name:'7'})).toBeVisible();
  expect(knowledge.history).toHaveBeenLastCalledWith('p1','legacy','2026-11-11','2026-11-17');
 });

 it('keeps daily data until manual refresh despite background updates',async()=>{
  const {api,knowledge,snapshot,listeners}=fixture();
  Object.assign(snapshot.projects[0],{trackingBasis:'결제 회귀 검증 체크리스트',sourceCapturedAt:'2026-11-16T07:00:00Z'});
  let resolveOld!:(response:ProjectHistory)=>void;
  vi.mocked(knowledge.history).mockImplementationOnce(()=>new Promise(resolve=>{resolveOld=resolve;})).mockResolvedValueOnce(dailyHistory(13));
  const user=userEvent.setup();render(<App api={api} knowledge={knowledge}/>);
  const panel=within(await screen.findByRole('region',{name:'프로젝트 일별 진행현황'}));
  await waitFor(()=>expect(knowledge.history).toHaveBeenCalledTimes(1));
  await act(async()=>{listeners.get('dashboard-updated')!(null);});
  expect(knowledge.history).toHaveBeenCalledTimes(1);
  await act(async()=>{resolveOld(dailyHistory(999));});
  await user.click(await panel.findByText(/일별 데이터 표/));
  const table=within(panel.getByRole('table'));
  expect(table.getByRole('cell',{name:'999'})).toBeInTheDocument();
  await user.click(panel.getByRole('button',{name:'일별 차트 새로고침'}));
  await waitFor(()=>expect(table.getByRole('cell',{name:'13'})).toBeInTheDocument());
  expect(table.getByRole('cell',{name:'13'})).toBeInTheDocument();
  expect(panel.getByText('결제 회귀 검증 체크리스트')).toBeInTheDocument();
  expect(panel.getByText('현재 집계 기준')).toBeInTheDocument();
  expect(panel.getByText('현재 자료 기준')).toBeInTheDocument();
  expect(table.queryByRole('cell',{name:'999'})).not.toBeInTheDocument();
 });

 it('keeps a date-only source basis as the original calendar date',async()=>{
  const {api,snapshot}=fixture();
  snapshot.projects[0].sourceCapturedAt='2026-02-08';
  render(<App api={api}/>);
  const panel=within(await screen.findByRole('region',{name:'프로젝트 일별 진행현황'}));
  expect(panel.getByText('현재 자료 기준')).toBeInTheDocument();
  expect(panel.getByText('2026-02-08')).toHaveAttribute('datetime','2026-02-08');
 });

 it('shows the first snapshot and registry when an update event overlaps a slow read',async()=>{
  const {api,snapshot,listeners}=fixture();
  const registry=await api.registry();
  vi.mocked(api.registry).mockClear();
  let resolveSnapshot!:(value:Snapshot)=>void;
  let resolveRegistry!:(value:Registry)=>void;
  const pendingSnapshot=new Promise<Snapshot>(resolve=>{resolveSnapshot=resolve;});
  const pendingRegistry=new Promise<Registry>(resolve=>{resolveRegistry=resolve;});
  vi.mocked(api.snapshot).mockReturnValueOnce(pendingSnapshot).mockReturnValue(new Promise(()=>{}));
  vi.mocked(api.registry).mockReturnValueOnce(pendingRegistry).mockReturnValue(new Promise(()=>{}));
  vi.useFakeTimers();
  try{
   await act(async()=>{render(<App api={api}/>);});
   await act(async()=>{
    await vi.advanceTimersByTimeAsync(5000);
    listeners.get('dashboard-updated')!(null);
    await vi.advanceTimersByTimeAsync(1000);
   });
   expect(api.snapshot).toHaveBeenCalledTimes(1);
   expect(api.registry).toHaveBeenCalledTimes(1);
   await act(async()=>{resolveSnapshot(snapshot);resolveRegistry(registry);});
   expect(screen.getByRole('button',{name:'DevDock 일별 진행현황 보기'})).toBeInTheDocument();
   fireEvent.click(screen.getByRole('button',{name:'모니터링'}));
   expect(screen.getByText('빌드 결과')).toBeInTheDocument();
  }finally{
   vi.useRealTimers();
  }
 });

 it('shows a delayed daily history response',async()=>{
  const {api,knowledge}=fixture();
  let resolveHistory!:(value:ProjectHistory)=>void;
  const pendingHistory=new Promise<ProjectHistory>(resolve=>{resolveHistory=resolve;});
  vi.mocked(knowledge.history).mockReturnValueOnce(pendingHistory).mockReturnValue(new Promise(()=>{}));
  vi.useFakeTimers();
  try{
   await act(async()=>{render(<App api={api} knowledge={knowledge}/>);});
   await act(async()=>{await vi.advanceTimersByTimeAsync(5000);});
   expect(knowledge.history).toHaveBeenCalledTimes(1);
   await act(async()=>{
    await vi.advanceTimersByTimeAsync(1000);
    resolveHistory(dailyHistory(42));
   });
   const panel=within(screen.getByRole('region',{name:'프로젝트 일별 진행현황'}));
   expect(panel.getByText('일별 데이터 표')).toBeInTheDocument();
   fireEvent.click(panel.getByText('일별 데이터 표'));
   const table=panel.getByText('DevDock 일별 진행현황').closest('table')!;
   expect(table).toHaveTextContent('42');
  }finally{
   vi.useRealTimers();
  }
 });

 it('switches daily history from an overview row and ignores stale results',async()=>{
  const {api,knowledge,snapshot}=fixture();
  snapshot.projects.push({...snapshot.projects[0],id:'p2',name:'다른 프로젝트'});
  let resolveProject!:(value:ProjectHistory)=>void;
  let resolvePeriod!:(value:ProjectHistory)=>void;
  vi.mocked(knowledge.history)
   .mockImplementationOnce(()=>new Promise(resolve=>{resolveProject=resolve;}))
   .mockImplementationOnce(()=>new Promise(resolve=>{resolvePeriod=resolve;}))
   .mockResolvedValue(dailyHistory(42,'p2','2026-11-11'));
  const user=userEvent.setup();render(<App api={api} knowledge={knowledge}/>);
  const panel=within(await screen.findByRole('region',{name:'프로젝트 일별 진행현황'}));
  const rows=within(screen.getByRole('region',{name:'프로젝트 진행상황'}));
  const other=rows.getByText('다른 프로젝트',{selector:'strong'});
  await user.click(other);
  expect(screen.getByRole('heading',{name:'워크스페이스 개요'})).toBeVisible();
  expect(rows.getByRole('button',{name:'다른 프로젝트 일별 진행현황 보기',pressed:true})).toHaveFocus();
  expect(rows.getByRole('button',{name:'DevDock 일별 진행현황 보기',pressed:false})).toBeVisible();
  expect(panel.getByRole('combobox',{name:'진행현황 프로젝트'})).toHaveValue('p2');
  await user.click(panel.getByText('기간 변경'));
  await user.selectOptions(panel.getByRole('combobox',{name:'기준별 차트 기간'}),'7');
  await user.click(await panel.findByText('일별 데이터 표'));
  const table=within(panel.getByRole('table'));
  expect(table.getByRole('cell',{name:'42'})).toBeInTheDocument();
  await act(async()=>{resolvePeriod(dailyHistory(98,'p2'));resolveProject(dailyHistory(99));});
  expect(table.getByRole('cell',{name:'42'})).toBeInTheDocument();
  expect(table.queryByRole('cell',{name:/98|99/})).not.toBeInTheDocument();
 });

 it('reselects an active project when the chosen project is removed',async()=>{
  const {api,knowledge,snapshot,listeners}=fixture();
  snapshot.projects.push({...snapshot.projects[0],id:'p2',name:'다른 프로젝트'});
  const user=userEvent.setup();render(<App api={api} knowledge={knowledge}/>);
  const panel=within(await screen.findByRole('region',{name:'프로젝트 일별 진행현황'}));
  const project=panel.getByRole('combobox',{name:'진행현황 프로젝트'});
  await user.selectOptions(project,'p2');
  await waitFor(()=>expect(knowledge.history).toHaveBeenLastCalledWith('p2','legacy','2026-10-19','2026-11-17'));
  snapshot.projects[1]={...snapshot.projects[1],archived:true};
  await act(async()=>{listeners.get('dashboard-updated')!(null);});
  expect(project).toHaveValue('p1');
  await waitFor(()=>expect(knowledge.history).toHaveBeenLastCalledWith('p1','legacy','2026-10-19','2026-11-17'));
  expect(knowledge.history).toHaveBeenCalledTimes(3);
  snapshot.projects=[];
  await act(async()=>{listeners.get('dashboard-updated')!(null);});
  expect(panel.queryByRole('combobox',{name:'진행현황 프로젝트'})).not.toBeInTheDocument();
  expect(panel.getByText(/연결된 프로젝트가 없습니다/)).toBeInTheDocument();
 });

 it('labels an unobserved enabled monitor separately from monitored health',async()=>{
  const {api,snapshot}=fixture();
  snapshot.monitorStatuses={m1:{state:'unknown',value:null,unit:null,reason:'상태 파일을 읽지 못했습니다.',checkedAt:snapshot.now}};
  const user=userEvent.setup();render(<App api={api}/>);
  await screen.findByRole('button',{name:'DevDock 일별 진행현황 보기'});
  await user.click(screen.getByRole('button',{name:'모니터링'}));
  expect(screen.getByText('사용 중')).toBeInTheDocument();
  expect(screen.getByText('확인 불가')).toBeInTheDocument();
  expect(screen.queryByText(/정상/)).not.toBeInTheDocument();
  expect(screen.getByText(/상태 코드: unknown/)).not.toBeVisible();
  expect(screen.getByText('상태 파일을 읽지 못했습니다.')).toBeInTheDocument();
 });

 it('describes the attendance prompt times and updates the help during editing',async()=>{
  const {api,snapshot}=fixture();
  snapshot.settings.startTime='08:15';
  const user=userEvent.setup();render(<App api={api}/>);
  expect(await screen.findByText(/08:15.*출근 확인/)).toBeInTheDocument();
  await user.click(screen.getAllByRole('button',{name:'설정'})[0]);
  expect(screen.getByText(/08:15 이상 08:30 미만/)).toBeInTheDocument();
  fireEvent.change(screen.getByLabelText('출근 확인 시작'),{target:{value:'08:20'}});
  expect(screen.getByText(/08:20 이상 08:30 미만/)).toBeInTheDocument();
  expect(api.saveSettings).not.toHaveBeenCalled();
 });

 it('traps modal focus and restores the opener after Escape or closing',async()=>{
  const {api}=fixture();const user=userEvent.setup();render(<StrictMode><App api={api}/></StrictMode>);
  await screen.findByRole('button',{name:'DevDock 일별 진행현황 보기'});
  const opener=screen.getByRole('button',{name:'프로젝트 연결'});
  await user.click(opener);
  const dialog=screen.getByRole('dialog');
  const close=within(dialog).getByRole('button',{name:'닫기'});
  const submit=within(dialog).getByRole('button',{name:'연결'});
  expect(within(dialog).getByLabelText('이름')).toHaveFocus();
  close.focus();await user.tab({shift:true});
  expect(submit).toHaveFocus();
  await user.tab();
  expect(close).toHaveFocus();
  await user.keyboard('{Escape}');
  expect(opener).toHaveFocus();
  await user.click(opener);
  await user.click(within(screen.getByRole('dialog')).getByRole('button',{name:'닫기'}));
  expect(opener).toHaveFocus();
 });
 it('displays selected project progress history with denominator changes',async()=>{
  const {api}=fixture();api.history=async(id)=>({monitorId:id,points:[],progress:id==='p1'?[ {at:'2026-11-17T00:00:00Z',projectId:'p1',total:5,verified:2,reportedComplete:1},{at:'2026-11-17T01:00:00Z',projectId:'p1',total:6,verified:3,reportedComplete:2},{at:'2026-11-17T01:00:00Z',projectId:'other',total:99,verified:99,reportedComplete:0}]:[]});const user=userEvent.setup();render(<App api={api}/>);await screen.findByRole('button',{name:'DevDock 일별 진행현황 보기'});await user.click(screen.getByRole('button',{name:/^프로젝트 1/}));await user.click(screen.getByRole('button',{name:'DevDock 상세 열기'}));expect(await screen.findByText('전체 작업 6')).toBeInTheDocument();expect(screen.getByText(/전체 작업 수 변경/)).toBeInTheDocument();expect(screen.getByRole('img',{name:'프로젝트 진행 추이 차트'})).toBeInTheDocument();
 });
 it('shows verification mode clearly',async()=>{const {api,snapshot}=fixture();snapshot.verificationMode=true;render(<App api={api}/>);expect(await screen.findByText(/검증 모드/)).toBeInTheDocument();});

 it('edits and removes a project while preserving the original',async()=>{
 const {api}=fixture();const user=userEvent.setup();render(<App api={api}/>);await screen.findByRole('button',{name:'DevDock 일별 진행현황 보기'});await user.click(screen.getByRole('button',{name:/^프로젝트 1/}));await user.click(screen.getByRole('button',{name:'DevDock 상세 열기'}));await user.click(screen.getByRole('button',{name:'프로젝트 수정'}));const name=screen.getByLabelText('이름');await user.clear(name);await user.type(name,'변경 프로젝트');await user.type(screen.getByLabelText('프로젝트 소개'),'팀 작업 현황 대시보드');await user.click(screen.getByRole('button',{name:'저장'}));expect(await screen.findByText('변경 프로젝트',{selector:'h2'})).toBeInTheDocument();expect(api.mutate).toHaveBeenCalledWith({entity:'project',action:'upsert',value:{id:'p1',name:'변경 프로젝트',root:'D:/work/DevDock',checklistPath:'',description:'팀 작업 현황 대시보드'}},1);await user.click(screen.getByRole('button',{name:'프로젝트 제거'}));expect(screen.getByText(/원본 파일과 프로젝트는 보존/)).toBeInTheDocument();await user.click(screen.getByRole('button',{name:'목록에서 제거'}));await waitFor(()=>expect(screen.queryByText('변경 프로젝트')).not.toBeInTheDocument());expect(api.mutate).toHaveBeenCalledWith({entity:'project',action:'remove',id:'p1'},2);
 });
 it('edits an existing monitor',async()=>{const {api}=fixture();const user=userEvent.setup();render(<App api={api}/>);await screen.findByRole('button',{name:'DevDock 일별 진행현황 보기'});await user.click(screen.getByRole('button',{name:'모니터링'}));await user.click(screen.getByRole('button',{name:'빌드 결과 수정'}));const name=screen.getByLabelText('이름');await user.clear(name);await user.type(name,'테스트 결과');await user.click(screen.getByRole('button',{name:'저장'}));expect(await screen.findByText('테스트 결과')).toBeInTheDocument();expect(api.mutate).toHaveBeenCalledWith({entity:'monitor',action:'upsert',value:{id:'m1',name:'테스트 결과',kind:'structuredStatus',source:'status.json',projectId:'p1',enabled:true}},1);});
 it('refreshes and closes the selected project with snapshots',async()=>{const {api,snapshot,listeners}=fixture();const user=userEvent.setup();render(<App api={api}/>);await screen.findByRole('button',{name:'DevDock 일별 진행현황 보기'});await user.click(screen.getByRole('button',{name:/^프로젝트 1/}));await user.click(screen.getByRole('button',{name:'DevDock 상세 열기'}));snapshot.projects=[{...snapshot.projects[0],verified:4}];listeners.get('dashboard-updated')!(null);expect(await screen.findByText('검증 완료 4',{selector:'span.good-text'})).toBeInTheDocument();snapshot.projects=[];listeners.get('dashboard-updated')!(null);await waitFor(()=>expect(screen.queryByRole('button',{name:'상세 닫기'})).not.toBeInTheDocument());});

 it('shows stale daemon and last known state separately',async()=>{const {api,snapshot}=fixture();Object.assign(snapshot.daemons[0],{freshness:'stale',transportState:'unknown',activityState:'unknown',lastKnown:{transportState:'healthy',activityState:'working'}});render(<App api={api}/>);expect(await screen.findByText(/오래된 관측/)).toBeInTheDocument();expect(screen.getByText(/마지막 관측.*응답 정상.*요청 처리 중/)).toBeInTheDocument();expect(screen.getByText(/화면 갱신/)).toBeInTheDocument();});
 it('shows the latest execution result separately from unconfirmed server state',async()=>{
  const {api,snapshot}=fixture();
  const run={attemptId:'a',requestedDate:snapshot.attendance.date,action:'checkIn',state:'uncertain',code:'UNCERTAIN',recordDate:null,time:null,message:'확인 필요',result:{code:'UNCERTAIN',message:'확인 필요'}};
  Object.assign(snapshot.attendance,{serverState:'unknown',lastRunsByAction:{checkIn:run,checkOut:null},runs:[run]});
  const user=userEvent.setup();render(<App api={api}/>);
  expect(await screen.findByText(/서버 상태.*확인 불가/)).toBeInTheDocument();
  await userEvent.click(screen.getByText('오늘의 근태'));
  expect(within(screen.getByRole('region',{name:'오늘의 근태'})).getByText('출근 결과 확인 필요')).toBeVisible();
  expect(screen.getByText(/UNCERTAIN/)).not.toBeVisible();
  await user.click(screen.getByText('근태 실행 이력'));
  expect(screen.getByText(/UNCERTAIN/)).toBeVisible();
 });
 it('displays task verification evidence and source errors',async()=>{const {api,snapshot}=fixture();Object.assign(snapshot.projects[0],{sourceErrors:['체크리스트 읽기 실패'],total:1,verified:1,reportedComplete:0,tasks:[{id:'t',projectId:'p1',title:'테스트 작업',state:'reportedComplete',revision:'1',verified:true,verificationEvidence:[{id:'e',kind:'test',success:true,subjectRevision:'1',reference:'test.log',verifiedAt:'2026-11-17T00:00:00Z'}]}]});const user=userEvent.setup();render(<App api={api}/>);await screen.findByRole('button',{name:'DevDock 일별 진행현황 보기'});await user.click(screen.getByRole('button',{name:/^프로젝트 1/}));await user.click(screen.getByRole('button',{name:'DevDock 상세 열기'}));expect(screen.getByText('테스트 작업')).toBeInTheDocument();expect(screen.getByText(/test.log/)).toBeInTheDocument();expect(screen.getByText(/체크리스트 읽기 실패/)).toBeInTheDocument();expect(screen.getAllByText('완료 보고 0').length).toBeGreaterThan(0);});
 it('shows monitor observation and restricts daemon source',async()=>{const {api,snapshot}=fixture();Object.assign(snapshot,{monitorStatuses:{m1:{state:'failed',value:7,unit:'건',reason:'수집 실패',checkedAt:'2026-11-17T00:00:00Z'}}});const user=userEvent.setup();render(<App api={api}/>);await screen.findByRole('button',{name:'DevDock 일별 진행현황 보기'});await user.click(screen.getByRole('button',{name:'모니터링'}));expect(screen.getByText(/수집 실패/)).toBeInTheDocument();await user.click(screen.getByRole('button',{name:'항목 추가'}));await user.selectOptions(screen.getByLabelText('종류'),'daemon');expect(screen.getByLabelText('데몬 대상')).toBeInTheDocument();});
 it('keeps the checkout prompt date when the snapshot date changes',async()=>{const {api,snapshot,listeners}=fixture();const user=userEvent.setup();render(<App api={api}/>);await screen.findByRole('button',{name:'DevDock 일별 진행현황 보기'});listeners.get('checkout-prompt')!({date:'2026-11-17'});expect(await screen.findByText(/2026-11-17.*퇴근/)).toBeInTheDocument();snapshot.attendance.date='2026-11-18';listeners.get('dashboard-updated')!(null);await user.click(screen.getByRole('button',{name:'오늘은 안 함'}));await waitFor(()=>expect(api.answerCheckout).toHaveBeenCalledWith(false,'2026-11-17'));});

 it('retains edit input and base revision after registry changes',async()=>{const {api,listeners,changeRegistry}=fixture();const user=userEvent.setup();render(<App api={api}/>);await screen.findByRole('button',{name:'DevDock 일별 진행현황 보기'});await user.click(screen.getByRole('button',{name:/^프로젝트 1/}));await user.click(screen.getByRole('button',{name:'DevDock 상세 열기'}));await user.click(screen.getByRole('button',{name:'프로젝트 수정'}));const name=screen.getByLabelText('이름');await user.clear(name);await user.type(name,'작성 중');changeRegistry();listeners.get('dashboard-updated')!(null);await waitFor(()=>expect(api.registry).toHaveBeenCalledTimes(2));await user.click(screen.getByRole('button',{name:'저장'}));expect(await screen.findByRole('alert')).toHaveTextContent(/충돌|conflict/);expect(screen.getByLabelText('이름')).toHaveValue('작성 중');await act(async()=>{listeners.get('dashboard-updated')!(null);});expect(screen.getByRole('alert')).toHaveTextContent(/conflict/);expect(screen.getByLabelText('이름')).toHaveValue('작성 중');});
 it('keeps an open form and save error without refreshing while idle',async()=>{
  const {api,knowledge}=fixture();
  vi.mocked(api.mutate).mockRejectedValueOnce(new Error('등록할 수 없습니다.'));
  vi.useFakeTimers();
  try{
   await act(async()=>{render(<App api={api} knowledge={knowledge}/>);});
   expect(knowledge.history).toHaveBeenCalledExactlyOnceWith('p1','legacy','2026-10-19','2026-11-17');
   fireEvent.click(screen.getByRole('button',{name:'프로젝트 연결'}));
   fireEvent.change(screen.getByLabelText('이름'),{target:{value:'작성 중인 프로젝트'}});
   fireEvent.change(screen.getByLabelText('프로젝트 폴더'),{target:{value:'C:/projects/review'}});
   await act(async()=>{fireEvent.click(within(screen.getByRole('dialog')).getByRole('button',{name:'연결'}));});
   expect(screen.getByRole('alert')).toHaveTextContent('등록할 수 없습니다.');
   await act(async()=>{await vi.advanceTimersByTimeAsync(5000);});
   expect(knowledge.history).toHaveBeenCalledTimes(1);
   expect(api.snapshot).toHaveBeenCalledTimes(1);
   expect(screen.getByRole('alert')).toHaveTextContent('등록할 수 없습니다.');
   expect(within(screen.getByRole('dialog')).getByLabelText('이름')).toHaveValue('작성 중인 프로젝트');
  }finally{
   vi.useRealTimers();
  }
 });
 it('saves settings once with the original revision and preserves conflicting edits',async()=>{const {api,snapshot,listeners}=fixture();Object.assign(snapshot.settings,{revision:1});api.saveSettings=vi.fn(async s=>{if(s.revision!==snapshot.settings.revision)throw new Error('revision conflict');return {...s,revision:s.revision+1};});const user=userEvent.setup();render(<App api={api}/>);await screen.findByRole('button',{name:'DevDock 일별 진행현황 보기'});await user.click(screen.getAllByRole('button',{name:'설정'})[0]);await user.selectOptions(screen.getByLabelText('원시 관측 보존 기간'),'14');snapshot.settings={...snapshot.settings,revision:2,attendanceEnabled:false};listeners.get('dashboard-updated')!(null);await waitFor(()=>expect(api.snapshot).toHaveBeenCalledTimes(2));await user.click(screen.getByRole('button',{name:'설정 저장'}));expect(await screen.findByRole('alert')).toHaveTextContent(/충돌|conflict/);expect(screen.getByLabelText('원시 관측 보존 기간')).toHaveValue('14');expect(api.setAutostart).not.toHaveBeenCalled();await act(async()=>{listeners.get('dashboard-updated')!(null);});expect(screen.getByRole('alert')).toHaveTextContent(/conflict/);expect(screen.getByLabelText('원시 관측 보존 기간')).toHaveValue('14');await user.click(screen.getByRole('button',{name:'최신 설정 불러오기'}));expect(screen.queryByRole('alert')).not.toBeInTheDocument();expect(screen.getByLabelText('원시 관측 보존 기간')).toHaveValue('7');expect(screen.getByLabelText(/출근·퇴근 확인 알림/)).not.toBeChecked();await user.click(screen.getByRole('button',{name:'설정 저장'}));await waitFor(()=>expect(api.saveSettings).toHaveBeenLastCalledWith(expect.objectContaining({revision:2,attendanceEnabled:false})));});

 it('informs the user when a dated checkout prompt expires',async()=>{const {api,listeners}=fixture();api.answerCheckout=vi.fn(async()=>({expired:true,date:'2026-11-17',answer:false}));const user=userEvent.setup();render(<App api={api}/>);await screen.findByRole('button',{name:'DevDock 일별 진행현황 보기'});listeners.get('checkout-prompt')!({date:'2026-11-17'});await user.click(await screen.findByRole('button',{name:'실행'}));expect(await screen.findByText(/만료되어 실행되지 않았습니다/)).toBeInTheDocument();});
 it('associates an invalid attendance range with the end time and focuses it',async()=>{
  const {api}=fixture();const user=userEvent.setup();render(<App api={api}/>);
  await user.click(screen.getByRole('button',{name:'설정'}));
  const start=await screen.findByLabelText('출근 확인 시작');
  const end=screen.getByLabelText('출근 확인 종료 미만');
  fireEvent.change(start,{target:{value:'12:00'}});
  await user.click(screen.getByRole('button',{name:'설정 저장'}));
  expect(end).toHaveFocus();
  expect(end).toHaveAttribute('aria-invalid','true');
  expect(end).toHaveAccessibleDescription('종료 시간은 시작 시간보다 늦어야 합니다.');
  expect(screen.queryByRole('button',{name:'최신 설정 불러오기'})).not.toBeInTheDocument();
  expect(api.saveSettings).not.toHaveBeenCalled();
 });

 it('shows attendance save errors beside the submit button and retains inputs',async()=>{
  const {api}=fixture();vi.mocked(api.saveSettings).mockRejectedValueOnce(Error('저장 장치 오류'));
  const user=userEvent.setup();render(<App api={api}/>);
  await user.click(screen.getByRole('button',{name:'설정'}));
  const end=await screen.findByLabelText('출근 확인 종료 미만');
  fireEvent.change(end,{target:{value:'08:25'}});
  const submit=screen.getByRole('button',{name:'설정 저장'});
  await user.click(submit);
  expect(await within(submit.closest('.settings-footer') as HTMLElement).findByRole('alert')).toHaveTextContent('저장 장치 오류');
  expect(end).toHaveValue('08:25');
  expect(screen.queryByRole('button',{name:'최신 설정 불러오기'})).not.toBeInTheDocument();
 });

 it('submits settings only once and keeps the revision',async()=>{const {api}=fixture();const user=userEvent.setup();render(<App api={api}/>);await screen.findByRole('button',{name:'DevDock 일별 진행현황 보기'});await user.click(screen.getAllByRole('button',{name:'설정'})[0]);await user.click(screen.getByLabelText(/Windows 로그인 시 시작/));await user.click(screen.getByRole('button',{name:'설정 저장'}));await waitFor(()=>expect(api.saveSettings).toHaveBeenCalledTimes(1));expect(api.saveSettings).toHaveBeenCalledWith(expect.objectContaining({revision:1,autostartEnabled:true}));expect(api.setAutostart).not.toHaveBeenCalled();});
 it('keeps a remove confirmation revision when registry changes',async()=>{const {api,listeners,changeRegistry}=fixture();const user=userEvent.setup();render(<App api={api}/>);await screen.findByRole('button',{name:'DevDock 일별 진행현황 보기'});await user.click(screen.getByRole('button',{name:'모니터링'}));await user.click(screen.getByRole('button',{name:'빌드 결과 제거'}));changeRegistry();listeners.get('dashboard-updated')!(null);await waitFor(()=>expect(api.registry).toHaveBeenCalledTimes(2));await user.click(screen.getByRole('button',{name:'항목 제거'}));expect(await screen.findByRole('alert')).toHaveTextContent(/conflict/);expect(screen.getByRole('dialog')).toBeInTheDocument();});

 it('signals readiness only after every event listener is registered',async()=>{
  const {api,listeners}=fixture();let release!:()=>void;const gate=new Promise<void>(resolve=>{release=resolve;});const subscribe=api.subscribe;api.subscribe=async(name,callback)=>{if(name==='checkout-prompt')await gate;return subscribe(name,callback);};Object.assign(api,{ready:async()=>{listeners.get('checkout-prompt')?.({date:'2026-11-17'});}});render(<App api={api}/>);await screen.findByRole('button',{name:'DevDock 일별 진행현황 보기'});expect(screen.queryByRole('dialog')).not.toBeInTheDocument();release();expect(await screen.findByText(/2026-11-17.*퇴근/)).toBeInTheDocument();
 });

 it('closes the resolved checkout prompt and shows attendance execution failure',async()=>{const {api,listeners}=fixture();api.answerCheckout=async()=>({expired:false,attendanceError:'근태 실행 실패'});const user=userEvent.setup();render(<App api={api}/>);await screen.findByRole('button',{name:'DevDock 일별 진행현황 보기'});listeners.get('checkout-prompt')!({date:'2026-11-17'});await user.click(await screen.findByRole('button',{name:'실행'}));expect(await screen.findByRole('alert')).toHaveTextContent('근태 실행 실패');expect(screen.queryByRole('dialog')).not.toBeInTheDocument();});
 it('keeps the checkout prompt open when resolving the answer fails',async()=>{const {api,listeners}=fixture();api.answerCheckout=async()=>{throw new Error('원장 저장 실패');};const user=userEvent.setup();render(<App api={api}/>);await screen.findByRole('button',{name:'DevDock 일별 진행현황 보기'});listeners.get('checkout-prompt')!({date:'2026-11-17'});await user.click(await screen.findByRole('button',{name:'실행'}));expect(await screen.findByRole('alert')).toHaveTextContent('원장 저장 실패');expect(screen.getByRole('dialog')).toBeInTheDocument();});

});


it('shows in-progress counts in the overview card and project detail', async()=>{
  const {api}=fixture();
  const user=userEvent.setup();
  render(<App api={api}/>);
  const row=await screen.findByRole('button',{name:'DevDock 일별 진행현황 보기'});
  expect(within(row).getByText('진행 중 1')).toBeInTheDocument();
  await user.click(screen.getByRole('button',{name:'전체 보기'}));
  await user.click(screen.getByRole('button',{name:'DevDock 상세 열기'}));
  expect(screen.getAllByText('진행 중 1')).toHaveLength(2);
});


it('keeps the current runtime summary without an activity feed or history page', async()=>{
  const {api,snapshot}=fixture();
  snapshot.events=[{id:'example',daemonId:'A',type:'turn/started',at:snapshot.now,message:'활동 테스트 이벤트'}];
  render(<App api={api}/>);
  expect(await screen.findByRole('region',{name:'데몬·근태 요약'})).toBeInTheDocument();
  const navigation=screen.getByRole('navigation',{name:'주요 탐색'});
  expect(within(navigation).queryByRole('button',{name:'활동 이력'})).toBeNull();
  expect(screen.queryByRole('heading',{name:'최근 활동'})).toBeNull();
  expect(screen.queryByText('활동 테스트 이벤트')).toBeNull();
});
