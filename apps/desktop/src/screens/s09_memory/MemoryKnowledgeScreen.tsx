import { useMemo, useState } from 'react';
import { createTranslator } from '@dictator-liberated/i18n';
import {
  SCREEN_STATE_INVENTORY,
  useBridge,
  type AnyScreenStateId,
  type MemoryKind,
  type MemoryStateId,
  type ScreenId,
} from '../../bridge';
import {
  ActivityIcon,
  Badge,
  Button,
  Card,
  CodeIcon,
  ConfirmDialog,
  DocumentIcon,
  ExternalLinkIcon,
  MemoryBrainIcon,
  PlusIcon,
  RefreshIcon,
  SearchIcon,
  SectionHeader,
  SegmentedControl,
  SelectMenu,
  SettingRow,
  SparkleCpuIcon,
  Switch,
  Tabs,
  TextInput,
  TrashIcon,
  UpdatesDownloadIcon,
  WarningTriangleIcon,
  type SelectMenuOption,
} from '../../components/ui';
import { useMotion } from '../../theme';
import '../s09_s15_styles.css';

export interface MemoryKnowledgeScreenProps {
  readonly stateOverride?: MemoryStateId;
  readonly highlightedSetting?: string;
  readonly onNavigateScreen?: (screen: ScreenId, state?: AnyScreenStateId) => void;
}

const MEMORY_STATES = SCREEN_STATE_INVENTORY['screen-memory'];

const STATE_LABELS: Record<MemoryStateId, string> = {
  'saved-memories': 'Saved Memories',
  'learned-knowledge': 'Learned Knowledge',
  'learn-toggle-off': 'Learning OFF',
  'empty-state': 'Empty State',
  'clear-confirm': 'Clear Confirm',
};

const MEMORY_CATEGORIES: readonly MemoryKind[] = [
  'Profile',
  'Preference',
  'Person',
  'Project',
  'Routine',
  'Fact',
];

export function MemoryKnowledgeScreen({
  stateOverride,
  highlightedSetting,
  onNavigateScreen,
}: MemoryKnowledgeScreenProps) {
  const { bridge, snapshot, runAction, pushToast } = useBridge();
  const { reducedMotion } = useMotion();
  const tr = useMemo(() => createTranslator(snapshot.locale), [snapshot.locale]);
  const isRu = snapshot.locale === 'ru';

  const getCategoryLabel = (cat: 'All' | MemoryKind): string => {
    switch (cat) {
      case 'All':
        return tr.t('plugins.filter.all');
      case 'Profile':
        return tr.t('memory.category.profile');
      case 'Preference':
        return tr.t('memory.category.preference');
      case 'Person':
        return tr.t('memory.category.person');
      case 'Project':
        return tr.t('memory.category.project');
      case 'Routine':
        return tr.t('memory.category.routine');
      case 'Fact':
        return tr.t('memory.category.fact');
    }
  };

  const activeState: MemoryStateId = stateOverride ?? snapshot.activeStates['screen-memory'];
  const mem = snapshot.memory;

  const isDebugStateBarVisible =
    import.meta.env.DEV &&
    typeof window !== 'undefined' &&
    new URLSearchParams(window.location.search).get('debug') === '1';

  const [newCategory, setNewCategory] = useState<MemoryKind>('Profile');
  const [newFact, setNewFact] = useState('');
  const [categoryFilter, setCategoryFilter] = useState<'All' | MemoryKind>('All');
  const [lessonFilter, setLessonFilter] = useState<'all' | 'fix' | 'pitfall' | 'recipe'>('all');
  const [recallInput, setRecallInput] = useState(mem.lastRecallQuery);
  const [reflectionReviewedAt, setReflectionReviewedAt] = useState<string | null>(null);
  const [clearModalOpen, setClearModalOpen] = useState(false);

  const digitsCount = newFact.replace(/\D/g, '').length;
  const hasSecretDigitsViolation = digitsCount >= 12;
  const overCharCap = newFact.length > 500;
  const atSavedCapacity = mem.savedMemories.length >= 400;

  const categoryOptions: readonly SelectMenuOption<MemoryKind>[] = useMemo(
    () => [
      { value: 'Profile', label: tr.t('memory.category.profile') },
      { value: 'Preference', label: tr.t('memory.category.preference') },
      { value: 'Person', label: tr.t('memory.category.person') },
      { value: 'Project', label: tr.t('memory.category.project') },
      { value: 'Routine', label: tr.t('memory.category.routine') },
      { value: 'Fact', label: tr.t('memory.category.fact') },
    ],
    [tr],
  );

  const visibleMemories = useMemo(() => {
    if (categoryFilter === 'All') {
      return mem.savedMemories;
    }
    return mem.savedMemories.filter((item) => item.kind === categoryFilter);
  }, [mem.savedMemories, categoryFilter]);

  const visibleLessons = useMemo(() => {
    if (lessonFilter === 'all') {
      return mem.lessonsAndRecipes;
    }
    return mem.lessonsAndRecipes.filter((item) => item.kind === lessonFilter);
  }, [mem.lessonsAndRecipes, lessonFilter]);

  const handleActionError = (err: unknown) => {
    pushToast({
      id: `mem-err-${Date.now()}`,
      text: err instanceof Error ? err.message : String(err),
      tone: 'error',
    });
  };

  const switchState = (next: MemoryStateId) => {
    void runAction((b) => b.setScreenState('screen-memory', next)).catch(handleActionError);
  };

  const handleAddMemory = () => {
    const trimmed = newFact.trim();
    if (!trimmed) return;
    if (hasSecretDigitsViolation) {
      pushToast({
        id: `mem-guard-${Date.now()}`,
        text: isRu
          ? 'Заблокировано: нельзя сохранять числа из 12 и более цифр'
          : 'Blocked: cannot store 12-digit or longer numbers',
        tone: 'error',
      });
      return;
    }
    void runAction((b) => b.addMemory(newCategory, trimmed))
      .then(() => {
        setNewFact('');
        pushToast({
          id: `mem-save-${Date.now()}`,
          text: tr.t('toast.memorySaved'),
          tone: 'success',
        });
      })
      .catch(handleActionError);
  };

  const lastReflectionIso = (
    mem as typeof mem & { readonly lastReflectionIso?: string | null }
  ).lastReflectionIso;
  const formattedLastReflection = useMemo(() => {
    if (!lastReflectionIso) return null;
    const parsed = new Date(lastReflectionIso);
    if (Number.isNaN(parsed.getTime())) return lastReflectionIso;
    return parsed.toLocaleString();
  }, [lastReflectionIso]);

  const handleRunReflection = async () => {
    try {
      await runAction((b) =>
        b.setMemoryPrefs({
          runDailyReview: true,
        } as Parameters<typeof b.setMemoryPrefs>[0] & { readonly runDailyReview?: boolean }),
      );
      setReflectionReviewedAt(isRu ? 'только что' : 'just now');
      pushToast({
        id: `mem-reflect-${Date.now()}`,
        text: isRu ? 'Ежедневный обзор памяти запущен' : 'Daily reflection started',
        tone: 'success',
      });
    } catch (err) {
      handleActionError(err);
    }
  };

  return (
    <div
      className="sen-screen-root motion-panel"
      data-layer="Screen_MemoryKnowledge"
      data-screen="screen-memory"
      data-state={activeState}
      data-reduced-motion={reducedMotion ? 'true' : 'false'}
      dir={tr.direction}
    >
      {isDebugStateBarVisible ? (
        <div className="sen-screen-statebar">
          <span className="sen-screen-statebar-title">
            <MemoryBrainIcon size={15} />
            <span>{tr.t('nav.screen.memory')}</span>
          </span>
          <div className="sen-state-pills" role="group" aria-label="Memory screen states">
            {MEMORY_STATES.map((st) => (
              <button
                key={st}
                type="button"
                data-state-switch={st}
                aria-pressed={activeState === st}
                className={['sen-state-pill', activeState === st ? 'is-active' : '']
                  .filter(Boolean)
                  .join(' ')}
                onClick={() => {
                  setClearModalOpen(false);
                  switchState(st);
                }}
              >
                {STATE_LABELS[st]}
              </button>
            ))}
          </div>
        </div>
      ) : null}

      {/* Primary Section Tabs + Clear Action */}
      <div className="sen-sticky-bar">
        <Tabs
          ariaLabel="Memory sections"
          value={activeState === 'learned-knowledge' ? 'learned-knowledge' : 'saved-memories'}
          onChange={(tab) => {
            switchState(tab);
          }}
          items={[
            {
              id: 'saved-memories',
              label: tr.t('memory.saved.title'),
            },
            {
              id: 'learned-knowledge',
              label: tr.t('memory.learned.title'),
            },
          ]}
        />
        <Button
          variant="destructive"
          size="sm"
          icon={<TrashIcon size={14} />}
          data-testid="memory-open-clear-btn"
          onClick={() => {
            setClearModalOpen(true);
          }}
        >
          {tr.t('memory.clearConfirm.confirmBtn')}
        </Button>
      </div>

      {/* State: saved-memories */}
      {activeState === 'saved-memories' ? (
        <div className="sen-stack" data-state="saved-memories">
          <Card data-layer="MemoryAgentProfileCard" data-testid="memory-agent-profile-card">
            <SectionHeader
              icon={<DocumentIcon size={16} />}
              title={tr.t('memory.agentProfile.title')}
              subtitle={tr.t('memory.agentProfile.subtitle')}
              actions={
                <Button
                  size="sm"
                  icon={<SparkleCpuIcon size={14} />}
                  data-testid="memory-agent-profile-model-btn"
                  onClick={() => {
                    if (onNavigateScreen) {
                      onNavigateScreen('screen-model');
                    } else {
                      void runAction((b) => b.navigate('screen-model')).catch(handleActionError);
                    }
                  }}
                >
                  {tr.t('memory.agentProfile.openInModel')}
                </Button>
              }
            />
            <div style={{ display: 'flex', flexWrap: 'wrap', gap: 8, alignItems: 'center' }}>
              <Button
                size="sm"
                icon={<ExternalLinkIcon size={14} />}
                data-testid="memory-agent-profile-open-memory-btn"
                onClick={() => {
                  if (bridge.openAgentProfileFile) {
                    void bridge.openAgentProfileFile('memory').catch(handleActionError);
                  }
                }}
              >
                <bdi dir="ltr">MEMORY.md</bdi>
              </Button>
              <Button
                size="sm"
                icon={<ExternalLinkIcon size={14} />}
                data-testid="memory-agent-profile-open-user-btn"
                onClick={() => {
                  if (bridge.openAgentProfileFile) {
                    void bridge.openAgentProfileFile('user').catch(handleActionError);
                  }
                }}
              >
                <bdi dir="ltr">USER.md</bdi>
              </Button>
              <Button
                size="sm"
                icon={<ExternalLinkIcon size={14} />}
                data-testid="memory-agent-profile-open-soul-btn"
                onClick={() => {
                  if (bridge.openAgentProfileFile) {
                    void bridge.openAgentProfileFile('soul').catch(handleActionError);
                  }
                }}
              >
                <bdi dir="ltr">SOUL.md</bdi>
              </Button>
            </div>
          </Card>

          <Card data-layer="MemoryTopConfigCard">
            <SectionHeader
              icon={<MemoryBrainIcon size={16} />}
              title={tr.t('memory.deepMemory.title')}
            />
            <SettingRow
              id="deep-memory-toggle"
              icon={<MemoryBrainIcon size={15} />}
              highlighted={highlightedSetting === 'deep-memory'}
              title={tr.t('memory.deepMemory.title')}
              description={
                isRu
                  ? `${mem.deepMemoryFactsCount} фактов · ${mem.deepMemoryObservationsCount} наблюдений · ${mem.deepMemoryPendingSync} в очереди · Синхр.: ${mem.deepMemoryLastSyncLabel}`
                  : `${mem.deepMemoryFactsCount} facts · ${mem.deepMemoryObservationsCount} observations · ${mem.deepMemoryPendingSync} pending · Last sync ${mem.deepMemoryLastSyncLabel}`
              }
              actions={
                <Switch
                  label={tr.t('memory.deepMemory.title')}
                  checked={mem.deepMemoryEnabled}
                  data-testid="switch-deep-memory"
                  onChange={(checked) => {
                    void runAction((b) => b.setMemoryPrefs({ deepMemoryEnabled: checked }))
                      .then(() => {
                        pushToast({
                          id: `mem-deep-${Date.now()}`,
                          text: tr.t('toast.settingsSaved'),
                          tone: 'success',
                        });
                      })
                      .catch(handleActionError);
                  }}
                />
              }
            />
            <SettingRow
              id="learn-usage-toggle"
              icon={<ActivityIcon size={15} />}
              highlighted={highlightedSetting === 'learn-usage'}
              title={tr.t('memory.learnUsage.title')}
              description={`${mem.usageEvents30dCount} ${isRu ? 'событий' : 'events'} · ${tr.t('memory.learnUsage.desc')}`}
              actions={
                <Switch
                  label={tr.t('memory.learnUsage.title')}
                  checked={mem.learnFromMessagingUsage}
                  data-testid="switch-learn-usage"
                  onChange={(checked) => {
                    void runAction((b) =>
                      b.setMemoryPrefs({ learnFromMessagingUsage: checked }),
                    )
                      .then(() => {
                        pushToast({
                          id: `mem-learn-${Date.now()}`,
                          text: tr.t('toast.settingsSaved'),
                          tone: 'success',
                        });
                      })
                      .catch(handleActionError);
                  }}
                />
              }
            />
            <SettingRow
              icon={<RefreshIcon size={15} />}
              title={tr.t('memory.reflection.title')}
              description={`${isRu ? 'Последний запуск:' : 'Last run:'} ${formattedLastReflection ?? reflectionReviewedAt ?? mem.lastDailyReflectionLabel}`}
              actions={
                <Button
                  size="sm"
                  icon={<RefreshIcon size={13} />}
                  data-testid="run-daily-review-btn"
                  onClick={() => {
                    void handleRunReflection();
                  }}
                >
                  {tr.t('memory.reflection.runNow')}
                </Button>
              }
            />
          </Card>

          <Card data-layer="SavedMemoriesCard">
            <SectionHeader
              icon={<DocumentIcon size={16} />}
              title={tr.t('memory.saved.title')}
              actions={<Badge mono>{mem.savedMemories.length}</Badge>}
            />

            <div className="sen-chip-list" role="group" aria-label={isRu ? 'Фильтр категорий памяти' : 'Filter memory categories'}>
              {(['All', ...MEMORY_CATEGORIES] as const).map((cat) => (
                <button
                  key={cat}
                  type="button"
                  aria-pressed={categoryFilter === cat}
                  className={['sen-state-pill', categoryFilter === cat ? 'is-active' : '']
                    .filter(Boolean)
                    .join(' ')}
                  onClick={() => {
                    setCategoryFilter(cat);
                  }}
                >
                  {getCategoryLabel(cat)}
                </button>
              ))}
            </div>

            {visibleMemories.length === 0 ? (
              <div className="sen-empty-well">{tr.t('memory.saved.empty')}</div>
            ) : (
              <div>
                {visibleMemories.map((item) => (
                  <SettingRow
                    key={item.id}
                    icon={<DocumentIcon size={14} />}
                    title={`[${getCategoryLabel(item.kind)}] ${item.content}`}
                    description={`${isRu ? 'Источник:' : 'Source:'} ${item.source} · ${item.ageLabel}`}
                    actions={
                      <Button
                        size="sm"
                        icon={<TrashIcon size={14} />}
                        data-testid={`forget-memory-${item.id}`}
                        onClick={() => {
                          void runAction((b) => b.forgetMemory(item.id))
                            .then(() => {
                              pushToast({
                                id: `mem-forget-${Date.now()}`,
                                text: tr.t('toast.memoryCleared'),
                                tone: 'success',
                              });
                            })
                            .catch(handleActionError);
                        }}
                      >
                        {tr.t('common.forget')}
                      </Button>
                    }
                  />
                ))}
              </div>
            )}

            <div className="sen-inline-form">
              <SelectMenu
                ariaLabel="Memory category"
                value={newCategory}
                options={categoryOptions}
                data-testid="memory-category-select"
                onChange={setNewCategory}
              />
              <div style={{ flex: '1 1 240px', minWidth: 0 }}>
                <TextInput
                  ariaLabel="New memory fact"
                  placeholder={tr.t('memory.saved.addPlaceholder')}
                  value={newFact}
                  data-testid="memory-add-input"
                  onChange={setNewFact}
                  onKeyDown={(e) => {
                    if (e.key === 'Enter') {
                      e.preventDefault();
                      handleAddMemory();
                    }
                  }}
                />
              </div>
              <Button
                variant="primary"
                size="sm"
                icon={<PlusIcon size={14} />}
                disabled={!newFact.trim() || overCharCap || atSavedCapacity}
                data-testid="memory-add-btn"
                onClick={handleAddMemory}
              >
                {tr.t('memory.saved.addBtn')}
              </Button>
            </div>
            {hasSecretDigitsViolation ? (
              <div style={{ fontSize: 12, color: 'var(--accent-destructive)' }} role="alert">
                {isRu ? (
                  <>
                    Нельзя сохранять числа из 12 и более цифр (введено цифр:{' '}
                    <bdi dir="ltr">{digitsCount}</bdi>).
                  </>
                ) : (
                  <>
                    Cannot store 12-digit or longer numbers (<bdi dir="ltr">{digitsCount}</bdi> digits
                    entered).
                  </>
                )}
              </div>
            ) : null}
          </Card>
        </div>
      ) : null}

      {/* State: learned-knowledge */}
      {activeState === 'learned-knowledge' ? (
        <div className="sen-stack" data-state="learned-knowledge">
          <Card>
            <SectionHeader
              title={tr.t('memory.recall.title')}
              icon={<SearchIcon size={16} />}
            />
            <div className="sen-inline-form" style={{ borderTop: 0, paddingTop: 0 }}>
              <div style={{ flex: '1 1 240px', minWidth: 0 }}>
                <TextInput
                  ariaLabel={tr.t('memory.recall.title')}
                  placeholder={
                    isRu
                      ? 'Спросите о прошлых решениях или фактах…'
                      : 'Ask about past decisions or facts…'
                  }
                  value={recallInput}
                  data-testid="memory-recall-input"
                  onChange={setRecallInput}
                  onKeyDown={(e) => {
                    if (e.key === 'Enter' && recallInput.trim()) {
                      e.preventDefault();
                      void runAction((b) => b.queryDeepMemory(recallInput.trim())).catch(
                        handleActionError,
                      );
                    }
                  }}
                />
              </div>
              <Button
                variant="primary"
                size="sm"
                icon={<SearchIcon size={14} />}
                disabled={!recallInput.trim()}
                data-testid="memory-recall-btn"
                onClick={() => {
                  if (!recallInput.trim()) return;
                  void runAction((b) => b.queryDeepMemory(recallInput.trim())).catch(
                    handleActionError,
                  );
                }}
              >
                {tr.t('memory.recall.queryBtn')}
              </Button>
            </div>
            {mem.lastRecallAnswer ? (
              <div className="sen-callout-accent" data-testid="memory-recall-answer">
                <div style={{ fontSize: 12.5, fontWeight: 500 }}>{mem.lastRecallAnswer}</div>
              </div>
            ) : null}
          </Card>

          <Card data-layer="LearnedToolKnowledgeCard">
            <SectionHeader
              icon={<CodeIcon size={16} />}
              title={tr.t('memory.learned.title')}
              actions={<Badge mono>{mem.lessonsAndRecipes.length}</Badge>}
            />
            <SegmentedControl
              ariaLabel="Filter learned items"
              value={lessonFilter}
              onChange={setLessonFilter}
              options={[
                { value: 'all', label: tr.t('plugins.filter.all') },
                { value: 'fix', label: tr.t('memory.learned.fixLesson') },
                { value: 'pitfall', label: tr.t('memory.learned.pitfall') },
                { value: 'recipe', label: tr.t('memory.learned.recipe') },
              ]}
            />
            {visibleLessons.length === 0 ? (
              <div className="sen-empty-well">{tr.t('common.noResults')}</div>
            ) : (
              <div>
                {visibleLessons.map((lesson) => (
                  <SettingRow
                    key={lesson.id}
                    icon={<CodeIcon size={14} />}
                    title={`[${lesson.kind.toUpperCase()}] ${lesson.title}`}
                    description={lesson.detail}
                    actions={
                      <Badge
                        tone={
                          lesson.status === 'active'
                            ? 'healthy'
                            : lesson.status === 'retired'
                              ? 'warning'
                              : 'neutral'
                        }
                      >
                        {lesson.status.toUpperCase()}
                      </Badge>
                    }
                  />
                ))}
              </div>
            )}
          </Card>
        </div>
      ) : null}

      {/* State: learn-toggle-off */}
      {activeState === 'learn-toggle-off' ? (
        <div className="sen-stack" data-state="learn-toggle-off">
          <Card variant="alert">
            <SectionHeader
              icon={<WarningTriangleIcon size={16} />}
              title={tr.t('memory.learnUsage.title')}
            />
            <SettingRow
              title={tr.t('memory.learnUsage.title')}
              description={tr.t('memory.learnOff.desc')}
              actions={
                <Switch
                  label={tr.t('memory.learnUsage.title')}
                  checked={false}
                  data-testid="switch-learn-usage-reenable"
                  onChange={(checked) => {
                    if (checked) {
                      void runAction((b) =>
                        b.setMemoryPrefs({ learnFromMessagingUsage: true }).then(() =>
                          b.setScreenState('screen-memory', 'saved-memories'),
                        ),
                      )
                        .then(() => {
                          pushToast({
                            id: `mem-learn-on-${Date.now()}`,
                            text: tr.t('toast.settingsSaved'),
                            tone: 'success',
                          });
                        })
                        .catch(handleActionError);
                    }
                  }}
                />
              }
            />
            <SettingRow
              icon={<MemoryBrainIcon size={15} />}
              title={tr.t('memory.deepMemoryBadge')}
              description={tr.t('memory.deepPaused')}
              actions={<Badge>{isRu ? 'ПАУЗА' : 'PAUSED'}</Badge>}
            />
          </Card>
        </div>
      ) : null}

      {/* State: empty-state */}
      {activeState === 'empty-state' ? (
        <div className="sen-stack" data-state="empty-state">
          <Card>
            <SectionHeader
              icon={<MemoryBrainIcon size={16} />}
              title={tr.t('nav.screen.memory')}
            />
            <div className="sen-empty-well" data-testid="memory-empty-state-box">
              {tr.t('memory.empty.desc')}
            </div>
            <SettingRow
              icon={<MemoryBrainIcon size={15} />}
              title={tr.t('memory.deepMemory.title')}
              actions={
                <div style={{ display: 'inline-flex', alignItems: 'center', gap: 8 }}>
                  <Badge mono>~400 MB</Badge>
                  <Button
                    variant="primary"
                    size="sm"
                    icon={<UpdatesDownloadIcon size={14} />}
                    data-testid="install-deep-memory-btn"
                    onClick={() => {
                      void runAction((b) => b.setMemoryPrefs({ deepMemoryEnabled: true }))
                        .then(() => {
                          pushToast({
                            id: `mem-deep-en-${Date.now()}`,
                            text: tr.t('toast.settingsSaved'),
                            tone: 'success',
                          });
                          if (onNavigateScreen) {
                            onNavigateScreen('screen-plugins', 'vm-add-ons' as AnyScreenStateId);
                          } else {
                            switchState('saved-memories');
                          }
                        })
                        .catch(handleActionError);
                    }}
                  >
                    {tr.t('memory.empty.installDeep')}
                  </Button>
                </div>
              }
            />
          </Card>
        </div>
      ) : null}

      {/* State: clear-confirm */}
      {activeState === 'clear-confirm' || clearModalOpen ? (
        <div data-state="clear-confirm">
          <ConfirmDialog
            open
            inline={activeState === 'clear-confirm' && !clearModalOpen}
            destructive
            allowRemember={false}
            title={tr.t('memory.clearConfirm.title')}
            toolLabel={tr.t('memory.storeTitle')}
            callerOrigin={isRu ? 'Настройки хоста' : 'Host Settings'}
            detailBody={tr.t('memory.clearConfirm.desc')}
            approveLabel={tr.t('memory.clearConfirm.confirmBtn')}
            declineLabel={tr.t('common.cancel')}
            data-testid="memory-clear-confirm-dialog"
            onDecline={() => {
              setClearModalOpen(false);
              if (activeState === 'clear-confirm') {
                switchState('saved-memories');
              }
            }}
            onApprove={() => {
              setClearModalOpen(false);
              void runAction((b) => b.clearAllMemories())
                .then(() => {
                  pushToast({
                    id: `mem-clear-all-${Date.now()}`,
                    text: tr.t('toast.memoryCleared'),
                    tone: 'success',
                  });
                })
                .catch(handleActionError);
            }}
          />
        </div>
      ) : null}
    </div>
  );
}
