// 프로젝트 재개 요청문이 Git 조회와 문서 근거를 프로젝트별로 표시하는지 검증한다.
import {render,screen,within,waitFor} from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import {expect,it,vi} from 'vitest';
import App from '../../src/App';
import {dashboardFixture,knowledgeFixture} from './knowledge-fixture';

const checkedAt='2026-11-20T06:00:00Z';

it('refreshes Git and copies only the selected project’s handover and Git state',async()=>{
 const api=dashboardFixture();
 const base=await api.snapshot();
 const other={...base.projects[0],id:'other',name:'두 번째 프로젝트',root:'C:/work/other'};
 const checkProjectGit=vi.fn(async(id:string,remote:boolean)=>({
  state:'ready' as const,branch:'main',head:id+'-local',dirty:id==='p',upstream:'origin/main',checkedAt,
  remote:remote?{state:'ok' as const,ref:'origin/main',head:id+'-remote',checkedAt}:undefined,
 }));
 const {api:knowledge}=knowledgeFixture({execute:async<T,>(command:string,args?:Record<string,unknown>)=>{
  if(command==='refresh_project_sources')return {sources:[]} as T;
  if(command==='project_refresh_changes')return {projects:[]} as T;
  if(command==='get_project_resume_documents')return {handovers:[{
   path:`C:/handovers/${args?.projectId}.md`,previousRemote:{ref:'origin/main',head:`${args?.projectId}-previous`},
  }],ledgers:[{path:`C:/work/${args?.projectId}/ledger.md`,kind:'local'}],issues:[]} as T;
  return {} as T;
 }});
 const user=userEvent.setup();
 render(<App api={{...api,snapshot:async()=>({...base,projects:[...base.projects,other]}),checkProjectGit}} knowledge={knowledge}/>);
 await user.click(await screen.findByRole('button',{name:'샘플 프로젝트 이어서 작업'}));
 const prompt=await screen.findByRole<HTMLTextAreaElement>('textbox',{name:'Codex 요청문'});
 expect(prompt.value).toContain('원격 미확인');
 await user.keyboard('{Escape}');
 await user.click(screen.getByRole('button',{name:'지금 확인'}));
 await screen.findByRole('region',{name:'새로고침 결과'});
 await user.click(screen.getByRole('button',{name:'샘플 프로젝트 이어서 작업'}));
 const first=await screen.findByRole<HTMLTextAreaElement>('textbox',{name:'Codex 요청문'});
 expect(first.value).toContain('C:/handovers/p.md');
 expect(first.value).toContain('C:/work/p/ledger.md');
 expect(first.value).toContain('p-previous');
 expect(first.value).toContain('p-remote');
 expect(first.value).toContain('p-local');
 expect(first.value).not.toContain('other-remote');
 await user.click(screen.getByRole('button',{name:'복사'}));
 expect(await navigator.clipboard.readText()).toBe(first.value);
 await user.keyboard('{Escape}');
 await user.click(screen.getByRole('button',{name:'두 번째 프로젝트 이어서 작업'}));
 const second=await screen.findByRole<HTMLTextAreaElement>('textbox',{name:'Codex 요청문'});
 expect(second.value).toContain('C:/handovers/other.md');
 expect(second.value).toContain('other-remote');
 expect(second.value).not.toContain('p-remote');
 expect(checkProjectGit.mock.calls).toEqual([['p',false],['p',true],['other',true],['p',false],['other',false]]);
});

it('selects the request for manual copying from project detail when clipboard access fails',async()=>{
 const user=userEvent.setup();
 const write=vi.spyOn(navigator.clipboard,'writeText').mockRejectedValue(new Error('denied'));
 try{
  const {api:knowledge}=knowledgeFixture({execute:async()=>{throw new Error('unavailable');}});
  render(<App api={dashboardFixture()} knowledge={knowledge}/>);
  await user.click(await screen.findByRole('button',{name:'샘플 프로젝트 상세 열기'}));
  const detail=await screen.findByRole('region',{name:'샘플 프로젝트'});
  await user.click(within(detail).getByRole('button',{name:'샘플 프로젝트 이어서 작업'}));
  const dialog=screen.getByRole('dialog',{name:'이어서 작업 · 샘플 프로젝트'});
  const prompt=await within(dialog).findByRole<HTMLTextAreaElement>('textbox',{name:'Codex 요청문'});
  expect(prompt.value).toContain('최신 핸드오버 문서를 찾아');
  await user.click(within(dialog).getByRole('button',{name:'복사'}));
  expect(await within(dialog).findByRole('alert')).toHaveTextContent('Ctrl+C');
  expect(prompt).toHaveFocus();
  expect(prompt.selectionEnd-prompt.selectionStart).toBe(prompt.value.length);
 }finally{write.mockRestore();}
});

it('keeps the last confirmed remote result and allows handover selection after a failed refresh',async()=>{
 const api=dashboardFixture();
 let fail=false;
 let upstreamIdentity='original';
 const checkProjectGit=vi.fn(async(_id:string,remote:boolean)=>({state:'ready' as const,branch:'main',head:'local',dirty:false,upstream:'origin/main',upstreamIdentity,checkedAt,
  remote:remote?{state:fail?'failed' as const:'ok' as const,ref:'origin/main',head:fail?undefined:'last-confirmed',checkedAt}:undefined,
 }));
 const {api:knowledge}=knowledgeFixture({execute:async<T,>(command:string)=>{
  if(command==='refresh_project_sources')return {sources:[]} as T;
  if(command==='project_refresh_changes')return {projects:[]} as T;
  return {handovers:[{path:'C:/handovers/new.md',date:'2026-11-20'},{path:'C:/handovers/closeout.md',date:'2026-11-20',nextTask:{id:'T-A02'}}],ledgers:[],issues:[]} as T;
 }});
 const user=userEvent.setup();
 render(<App api={{...api,checkProjectGit}} knowledge={knowledge}/>);
 await screen.findByRole('button',{name:'샘플 프로젝트 이어서 작업'});
 await user.click(screen.getByRole('button',{name:'지금 확인'}));
 await screen.findByRole('region',{name:'새로고침 결과'});
 fail=true;
 await user.click(screen.getByRole('button',{name:'지금 확인'}));
 await waitFor(()=>expect(screen.getByRole('region',{name:'새로고침 결과'})).toHaveTextContent('원격 Git 확인 실패'));
 await user.click(screen.getByRole('button',{name:'샘플 프로젝트 이어서 작업'}));
 const dialog=screen.getByRole('dialog',{name:'이어서 작업 · 샘플 프로젝트'});
 await user.selectOptions(await within(dialog).findByLabelText('핸드오버 문서'),'C:/handovers/closeout.md');
 const prompt=within(dialog).getByRole<HTMLTextAreaElement>('textbox',{name:'Codex 요청문'});
 expect(prompt.value).toContain('원격 확인 실패');
 expect(prompt.value).toContain('last-confirmed');
 expect(prompt.value).toContain('T-A02');
 expect(prompt.value).toContain('작업 원장을 찾아');
 await user.keyboard('{Escape}');
 upstreamIdentity='changed';
 await user.click(screen.getByRole('button',{name:'샘플 프로젝트 이어서 작업'}));
 const changed=await screen.findByRole<HTMLTextAreaElement>('textbox',{name:'Codex 요청문'});
 expect(changed.value).toContain('원격 미확인');
 expect(changed.value).not.toContain('last-confirmed');
});
