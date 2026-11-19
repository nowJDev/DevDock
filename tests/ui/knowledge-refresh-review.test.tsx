// 새로고침에서 발견한 문서 검토와 진행 기준 전환을 검증한다.
import {render,screen,within,waitFor} from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import {describe,it,expect,vi} from 'vitest';
import ProjectKnowledge from '../../src/knowledge/ProjectKnowledge';
import type {ProjectProgress} from '../../src/contracts';
import type {ImportPreview,ProgressBasis,ProjectProgressView} from '../../src/knowledge/contracts';
import {knowledgeFixture} from './knowledge-fixture';

const document={versionId:'v-new',documentId:'d-new',sourceId:'s',bytes:123,path:'변경된 작업.md',kind:'handover',sha256:'new',capturedAt:'2026-11-20T00:00:00Z'};
const project:ProjectProgress={id:'p',name:'프로젝트',root:'C:/work/p',total:1,verified:0,reportedComplete:0,inProgress:0,blocked:0,updatedAt:null,currentTask:'',tasks:[]};
const basis:ProgressBasis={basisId:'b',version:1,projectId:'p',name:'기본 작업 기준',kind:'development',authoritativeSourceIds:[],sourceVersionIds:[],tasks:[{taskId:'T1',title:'작업 항목',revision:1,state:'pending'}]};
const counts={total:1,verified:0,reportedComplete:0,inProgress:0,blocked:0};
const managed:ProjectProgressView={projectId:'p',mode:'managed',revision:2,basis,bases:[basis],counts,reportRatio:0,verifiedRatio:0,sourceFreshness:'unlinked'};
const preview:ImportPreview={jobId:'job',projectId:'p',basisId:'b',expectedProjectRevision:2,inputVersionIds:['v-new'],conflicts:[],candidates:[{candidateId:'c',fingerprint:'hash',kind:'currentTaskUpdate',sourceSpans:[{versionId:'v-new',sha256:'new',locator:{lines:{start:2,end:3}}}],proposedChanges:{taskId:'T1',state:'reportedComplete',expectedTaskRevision:1},reviewState:'accepted'}]};

describe('새로고침 자료 검토',()=>{
 it('opens only changed documents and uses their exact versions after explicit selection',async()=>{
  const user=userEvent.setup(),f=knowledgeFixture({
   progress:vi.fn(async()=>managed),
   documents:vi.fn(async()=>({documents:[{...document,versionId:'v-old',path:'이전 자료.md',bytes:123,sourceId:'s'}],page:0,pageSize:100})),
  });
  render(<ProjectKnowledge api={f.api} project={{...project,progressMode:'managed'}} refreshVersion={0}
   refreshReview={{projectId:'p',mode:'managed',documents:[document]}}/>);
  expect(screen.getByRole('tab',{name:'핸드오버·문서'})).toHaveAttribute('aria-selected','true');
  const choice=screen.getByRole('checkbox',{name:'변경된 작업.md 분석에 포함'});
  expect(choice).not.toBeChecked();
  expect(screen.queryByText('이전 자료.md')).not.toBeInTheDocument();
  await user.click(choice);
  await user.click(screen.getByRole('button',{name:'Codex 분석 요청'}));
  expect(f.api.createAnalysis).toHaveBeenCalledWith('p',['v-new'],'b',1);
 });

 it('requires an explicit preview confirmation before switching a legacy count to a managed basis',async()=>{
  const user=userEvent.setup(),f=knowledgeFixture({progress:vi.fn(async()=>({...managed,mode:'legacy' as const}))}),onRefreshApplied=vi.fn();
  const execute=vi.fn(async(command:string,_args?:Record<string,unknown>)=>{
   if(command==='preview_refresh_cutover')return {projectId:'p',basisId:'b',basisName:basis.name,currentCounts:counts,proposedCounts:counts,token:'cutover-preview'};
   if(command==='apply_refresh_cutover'){
    vi.mocked(f.api.progress).mockResolvedValue(managed);
    return managed;
   }
   throw Error(command);
  });
  f.api.execute=async<T,>(command:string,args?:Record<string,unknown>)=>await execute(command,args) as T;
  render(<ProjectKnowledge api={f.api} project={project} refreshVersion={0} onRefreshApplied={onRefreshApplied}
   refreshReview={{projectId:'p',mode:'legacy',documents:[document]}}/>);
  await user.click(screen.getByRole('checkbox',{name:'변경된 작업.md 분석에 포함'}));
  expect(screen.getByRole('button',{name:'Codex 분석 요청'})).toBeDisabled();
  await user.click(await screen.findByRole('button',{name:'집계 전환 미리보기'}));
  expect(await screen.findByText('0 / 1 → 0 / 1')).toBeVisible();
  expect(execute).toHaveBeenLastCalledWith('preview_refresh_cutover',{projectId:'p',basisId:'b'});
  expect(onRefreshApplied).not.toHaveBeenCalled();
  await user.click(screen.getByRole('button',{name:'관리 기준으로 전환'}));
  expect(execute).toHaveBeenLastCalledWith('apply_refresh_cutover',{projectId:'p',basisId:'b',token:'cutover-preview'});
  expect(onRefreshApplied).toHaveBeenCalledOnce();
  expect(screen.getByRole('button',{name:'Codex 분석 요청'})).toBeEnabled();
 });

 it('waits for the selected default basis before asking Codex to analyze',async()=>{
  const side:ProgressBasis={...basis,basisId:'side',name:'별도 진행 기준'};
  const main={...managed,bases:[basis,side]},alternate={...main,basis:side};
  let defaultLoads=0;
  let finishDefault!:(view:ProjectProgressView)=>void;
  const deferred=new Promise<ProjectProgressView>(resolve=>{finishDefault=resolve;});
  const f=knowledgeFixture({
   progress:vi.fn(async(_projectId,basisId)=>basisId==='side'?alternate:++defaultLoads===1?main:deferred),
  });
  const user=userEvent.setup();
  render(<ProjectKnowledge api={f.api} project={{...project,progressMode:'managed'}} refreshVersion={0}
   refreshReview={{projectId:'p',mode:'managed',documents:[document]}}/>);
  const basisPicker=await screen.findByLabelText('분석할 진행 기준');
  await user.click(screen.getByRole('checkbox',{name:'변경된 작업.md 분석에 포함'}));
  await user.selectOptions(basisPicker,'side');
  const submit=screen.getByRole('button',{name:'Codex 분석 요청'});
  await waitFor(()=>expect(submit).toBeEnabled());
  await user.selectOptions(basisPicker,'');
  expect(submit).toBeDisabled();
  finishDefault(main);
  await waitFor(()=>expect(submit).toBeEnabled());
  await user.click(submit);
  expect(f.api.createAnalysis).toHaveBeenCalledWith('p',['v-new'],'b',1);
 });

 it('shows the approved state change, opens its evidence, and refreshes after application',async()=>{
  const user=userEvent.setup(),onRefreshApplied=vi.fn(),f=knowledgeFixture({
   progress:vi.fn(async()=>managed),parse:vi.fn(async()=>preview),
   read:vi.fn(async()=>({versionId:'v-new',sha256:'new',start:2,totalLines:3,text:'변경 근거'})),
  });
  const execute=vi.fn(async()=>({}));
  f.api.execute=async<T,>()=>await execute() as T;
  render(<ProjectKnowledge api={f.api} project={{...project,progressMode:'managed'}} refreshVersion={0} onRefreshApplied={onRefreshApplied}
   refreshReview={{projectId:'p',mode:'managed',documents:[document]}}/>);
  await user.click(screen.getByRole('checkbox',{name:'변경된 작업.md 분석에 포함'}));
  await user.click(screen.getByRole('button',{name:'정형 문서 분석'}));
  expect(await screen.findByText('미착수 → 완료 보고')).toBeVisible();
  await user.click(screen.getByText('원문 근거 1개'));
  await user.click(screen.getByRole('button',{name:'변경된 작업.md · 2~3행 보기'}));
  const dialog=await screen.findByRole('dialog');
  expect(await within(dialog).findByText('변경 근거')).toBeVisible();
  await user.keyboard('{Escape}');
  await user.click(screen.getByRole('checkbox',{name:'현재 작업 상태 후보 선택'}));
  expect(screen.getByText('0 / 1 → 1 / 1')).toBeVisible();
  await user.click(screen.getByRole('button',{name:'선택 반영'}));
  await waitFor(()=>expect(onRefreshApplied).toHaveBeenCalledOnce());
 });
 it('rechecks sources and keeps remaining task comparisons after a partial application',async()=>{
  const second={...basis.tasks[0],taskId:'T2',title:'두 번째 작업'};
  const pair:ProgressBasis={...basis,tasks:[...basis.tasks,second]};
  const firstView={...managed,basis:pair,bases:[pair],counts:{...counts,total:2}};
  const secondCandidate={...preview.candidates[0],candidateId:'second',proposedChanges:{taskId:'T2',state:'reportedComplete',expectedTaskRevision:1}};
  const pairPreview={...preview,candidates:[...preview.candidates,secondCandidate]};
  const after=()=>({...pairPreview,expectedProjectRevision:3,candidates:[{...preview.candidates[0],applied:true},secondCandidate]});
  const f=knowledgeFixture({progress:vi.fn(async()=>firstView),parse:vi.fn(async()=>pairPreview),preview:vi.fn(async()=>after())});
  const user=userEvent.setup();
  let finish!:(result:unknown)=>void;
  const pending=new Promise(resolve=>{finish=resolve;});
  const execute=vi.fn(async(_command:string,_args?:Record<string,unknown>)=>{
   await pending;
   const next:ProgressBasis={...pair,tasks:[{...basis.tasks[0],state:'reportedComplete'},second]};
   vi.mocked(f.api.progress).mockResolvedValue({...firstView,revision:3,basis:next,bases:[next],counts:{...firstView.counts,reportedComplete:1}});
   return {};
  });
  f.api.execute=async<T,>(command:string,args?:Record<string,unknown>)=>await execute(command,args) as T;
  render(<ProjectKnowledge api={f.api} project={{...project,total:2,progressMode:'managed'}} refreshVersion={0}
   refreshReview={{projectId:'p',mode:'managed',documents:[document]}}/>);
  await user.click(screen.getByRole('checkbox',{name:'변경된 작업.md 분석에 포함'}));
  await user.click(screen.getByRole('button',{name:'정형 문서 분석'}));
  await user.click((await screen.findAllByRole('checkbox',{name:'현재 작업 상태 후보 선택'}))[0]);
  await user.click(screen.getByRole('button',{name:'선택 반영'}));
  expect(screen.getByRole('button',{name:'원문 다시 확인 및 반영 중'})).toBeDisabled();
  expect(execute).toHaveBeenCalledWith('apply_import',{selection:expect.objectContaining({recheckSources:true,candidateIds:['c']})});
  finish({});
  await waitFor(()=>expect(screen.getAllByRole('checkbox',{name:'현재 작업 상태 후보 선택'})).toHaveLength(1));
  await user.click(screen.getByRole('checkbox',{name:'현재 작업 상태 후보 선택'}));
  expect(await screen.findByText('1 / 2 → 2 / 2')).toBeVisible();
 });

 it('requires explicit confirmation before marking only selected changed documents as reviewed',async()=>{
  const other={...document,versionId:'v-other',documentId:'d-other',path:'남은 자료.md',sha256:'other'};
  const f=knowledgeFixture({progress:vi.fn(async()=>managed)}),onRefreshApplied=vi.fn(),user=userEvent.setup();
  const execute=vi.fn(async(_command:string,_args?:Record<string,unknown>)=>({}));
  f.api.execute=async<T,>(command:string,args?:Record<string,unknown>)=>await execute(command,args) as T;
  render(<ProjectKnowledge api={f.api} project={{...project,progressMode:'managed'}} refreshVersion={0} onRefreshApplied={onRefreshApplied}
   refreshReview={{projectId:'p',mode:'managed',documents:[document,other]}}/>);
  await user.click(screen.getByRole('checkbox',{name:'변경된 작업.md 분석에 포함'}));
  await user.click(screen.getByRole('button',{name:'변경 없음으로 확인'}));
  const dialog=screen.getByRole('dialog',{name:'변경 없음으로 확인'});
  expect(within(dialog).getByText(document.path)).toBeVisible();
  expect(within(dialog).queryByText(other.path)).not.toBeInTheDocument();
  expect(execute).not.toHaveBeenCalled();
  await user.click(within(dialog).getByRole('button',{name:'선택 자료 확인 처리'}));
  expect(execute).toHaveBeenCalledWith('acknowledge_refresh_documents',{projectId:'p',versionIds:['v-new'],expectedProjectRevision:2});
  expect(screen.queryByRole('checkbox',{name:'변경된 작업.md 분석에 포함'})).not.toBeInTheDocument();
  expect(screen.getByRole('checkbox',{name:'남은 자료.md 분석에 포함'})).not.toBeChecked();
  expect(onRefreshApplied).toHaveBeenCalledOnce();
 });

 it('opens the existing basis editor to reconnect selected document versions',async()=>{
  const basisWithSource={...basis,authoritativeSourceIds:['s'],sourceVersionIds:['v-old']};
  const view={...managed,basis:basisWithSource,bases:[basisWithSource],sourceFreshness:'unappliedChange'};
  const f=knowledgeFixture({progress:vi.fn(async()=>view),documents:vi.fn(async()=>({documents:[document],page:0,pageSize:100}))});
  const execute=vi.fn(async(_command:string,_args?:Record<string,unknown>)=>({}));
  f.api.execute=async<T,>(command:string,args?:Record<string,unknown>)=>await execute(command,args) as T;
  const user=userEvent.setup();
  render(<ProjectKnowledge api={f.api} project={{...project,progressMode:'managed'}} refreshVersion={0}/>);
  await user.click(screen.getByRole('tab',{name:'체크리스트'}));
  await user.click(await screen.findByRole('button',{name:'문서 버전 다시 연결'}));
  expect(screen.getByRole('tab',{name:'핸드오버·문서'})).toHaveAttribute('aria-selected','true');
  await user.click(screen.getByRole('checkbox',{name:'변경된 작업.md 기준 원문으로 선택'}));
  await user.click(screen.getByRole('button',{name:'기준 편집으로 돌아가기'}));
  expect(screen.getByRole('tab',{name:'체크리스트'})).toHaveAttribute('aria-selected','true');
  await user.click(screen.getByRole('button',{name:'진행 기준 저장'}));
  expect(execute).toHaveBeenCalledWith('save_progress_basis',expect.objectContaining({
   basis:expect.objectContaining({basisId:'b',version:2,authoritativeSourceIds:['s'],sourceVersionIds:['v-new']}),
   expectedProjectRevision:2,
  }));
 });
});
