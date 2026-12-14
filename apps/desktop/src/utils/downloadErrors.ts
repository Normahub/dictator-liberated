import type { SupportedLocale } from '@dictator-liberated/i18n';
import type { AppSnapshot, VmAddonItem } from '../bridge/types';

export type DownloadFailureReason =
  | 'network'
  | 'disk-space'
  | 'interrupted'
  | 'blocked'
  | 'integrity'
  | 'vm_boot_failed'
  | 'vm-unavailable'
  | 'unknown';

export type DownloadComponentKind =
  | 'workspace'
  | 'whisper'
  | 'desktop'
  | 'addon'
  | 'app-update';

export interface DownloadFailureExplanation {
  readonly reason: DownloadFailureReason;
  readonly statusBadge: string;
  readonly reasonBadge: string;
  readonly title: string;
  readonly summary: string;
  readonly hints: readonly string[];
  readonly retryLabel: string;
  readonly detailsLabel: string;
  readonly attemptLabel: string | null;
  readonly rawError: string | null;
}

/**
 * Strict installed check: if an addon record exists, NEVER trust a stale boolean
 * when `installed` is false or a download failure `backoffNote` is active.
 */
export function isComponentStrictlyInstalled(
  addon: VmAddonItem | undefined,
  fallbackFlag: boolean,
): boolean {
  if (addon) {
    return Boolean(addon.installed && !addon.backoffNote);
  }
  return Boolean(fallbackFlag);
}

/**
 * Resolve the most specific workspace/provisioning error available from snapshot state.
 */
export function extractWorkspaceErrorFromSnapshot(snapshot: AppSnapshot): string | null {
  const direct = snapshot.provisioning.lastError?.trim();
  if (direct) return direct;
  if (snapshot.vm.phase !== 'Failed') return null;
  const lines = snapshot.vm.consoleLines ?? [];
  for (let i = lines.length - 1; i >= 0; i -= 1) {
    const line = (lines[i] ?? '').trim();
    if (!line) continue;
    const lower = line.toLowerCase();
    if (
      lower.includes('error:') ||
      lower.includes('[failed]') ||
      lower.includes('curl: (') ||
      lower.includes('no space') ||
      lower.includes('enospc') ||
      lower.includes('checksum') ||
      lower.includes('libcrypto') ||
      lower.includes('vm exited') ||
      lower.includes('[qemu]') ||
      lower.includes('[boot]') ||
      lower.includes('bdsdxe') ||
      lower.includes('grub>') ||
      lower.includes('readiness')
    ) {
      return line;
    }
  }
  return 'Workspace provisioning failed';
}

export function resolveComponentKindFromAddonId(addonId: string): DownloadComponentKind {
  const id = addonId.trim().toLowerCase();
  if (id === 'whisper') return 'whisper';
  if (id === 'desktop') return 'desktop';
  return 'addon';
}

export function classifyDownloadError(rawError: string | null | undefined): DownloadFailureReason {
  const text = (rawError ?? '').trim().toLowerCase();
  if (!text) return 'unknown';

  if (
    text.includes('no space left') ||
    text.includes('enospc') ||
    text.includes('not enough space') ||
    text.includes('disk full') ||
    text.includes('insufficient space') ||
    text.includes('insufficient free') ||
    text.includes('quota exceeded') ||
    text.includes('storage full')
  ) {
    return 'disk-space';
  }

  if (
    text.includes('sha-256') ||
    text.includes('sha256') ||
    text.includes('sha-512') ||
    text.includes('sha512') ||
    text.includes('checksum') ||
    text.includes('digest') ||
    text.includes('mismatch') ||
    text.includes('corrupt') ||
    text.includes('invalid archive') ||
    text.includes('truncated') ||
    text.includes('libcrypto') ||
    text.includes('missing runtime dll') ||
    text.includes('failed startup self-test')
  ) {
    return 'integrity';
  }

  if (
    text.includes('vm internet is disabled') ||
    text.includes('403') ||
    text.includes('401') ||
    text.includes('451') ||
    text.includes('407') ||
    text.includes('forbidden') ||
    text.includes('blocked') ||
    text.includes('ssrf') ||
    text.includes('permission denied') ||
    text.includes('access denied') ||
    text.includes('eacces') ||
    text.includes('eperm') ||
    text.includes('uac') ||
    text.includes('cancelled by user') ||
    text.includes('antivirus') ||
    text.includes('firewall') ||
    text.includes('defender') ||
    text.includes('tls') ||
    text.includes('ssl') ||
    text.includes('certificate') ||
    text.includes('x509') ||
    text.includes('proxy auth')
  ) {
    return 'blocked';
  }

  if (
    text.includes('timed out waiting for guest vm readiness') ||
    text.includes('vm readiness') ||
    text.includes('guest vm') ||
    text.includes('grub>') ||
    text.includes('bdsdxe') ||
    text.includes('qemu') ||
    text.includes('[boot] error')
  ) {
    return 'vm_boot_failed';
  }

  if (
    text.includes('timed out') ||
    text.includes('timeout') ||
    text.includes('reset by peer') ||
    text.includes('broken pipe') ||
    text.includes('unexpected eof') ||
    text.includes('early eof') ||
    text.includes('partial') ||
    text.includes('curl: (18)') ||
    text.includes('curl: (28)') ||
    text.includes('curl: (56)') ||
    text.includes('aborted') ||
    text.includes('interrupted') ||
    text.includes('stalled') ||
    text.includes('stream closed')
  ) {
    return 'interrupted';
  }

  if (
    text.includes('dns') ||
    text.includes('enotfound') ||
    text.includes('could not resolve') ||
    text.includes('resolve host') ||
    text.includes('connection refused') ||
    text.includes('network unreachable') ||
    text.includes('err_internet_disconnected') ||
    text.includes('offline') ||
    text.includes('failed to connect') ||
    text.includes('curl: (6)') ||
    text.includes('curl: (7)') ||
    text.includes('no route to host') ||
    text.includes('unreachable') ||
    text.includes('preflight') ||
    text.includes('mirror')
  ) {
    return 'network';
  }

  if (
    text.includes('vm is not running') ||
    text.includes('console channel not connected') ||
    text.includes('not provisioned') ||
    text.includes('vm exited') ||
    text.includes('guest gateway') ||
    text.includes('hyper-v') ||
    text.includes('whpx') ||
    text.includes('kvm') ||
    text.includes('virtualization')
  ) {
    return 'vm-unavailable';
  }

  return 'unknown';
}

interface LocaleCopy {
  readonly statusBadge: string;
  readonly retryLabel: string;
  readonly bootFailureStatusBadge: string;
  readonly bootFailureRetryLabel: string;
  readonly bootFailureTitleTemplate: (name: string) => string;
  readonly detailsLabel: string;
  readonly attemptPrefix: string;
  readonly reasonBadges: Record<DownloadFailureReason, string>;
  readonly reasonExplanations: Record<DownloadFailureReason, string>;
  readonly hints: Record<DownloadFailureReason, readonly string[]>;
  readonly componentLabels: Record<
    DownloadComponentKind,
    {
      readonly name: (custom?: string) => string;
      readonly unavailableImpact: (custom?: string) => string;
    }
  >;
  readonly titleTemplate: (name: string) => string;
}

const LOCALE_COPY: Record<SupportedLocale, LocaleCopy> = {
  ru: {
    statusBadge: 'Не скачалось',
    retryLabel: 'Повторить скачивание',
    bootFailureStatusBadge: 'Ошибка запуска',
    bootFailureRetryLabel: 'Повторить запуск',
    bootFailureTitleTemplate: (name) => `Не удалось запустить: ${name}`,
    detailsLabel: 'Технические детали',
    attemptPrefix: 'Попытка',
    reasonBadges: {
      network: 'Нет сети',
      'disk-space': 'Мало места на диске',
      interrupted: 'Обрыв загрузки',
      blocked: 'Блокировка',
      integrity: 'Файл повреждён',
      vm_boot_failed: 'Ошибка запуска ВМ',
      'vm-unavailable': 'ВМ не запущена',
      unknown: 'Ошибка загрузки',
    },
    reasonExplanations: {
      network: 'Причина: нет подключения к интернету или сервер загрузки сейчас недоступен.',
      'disk-space': 'Причина: на диске недостаточно свободного места для скачивания и распаковки.',
      interrupted: 'Причина: соединение оборвалось или истекло время ожидания во время загрузки.',
      blocked:
        'Причина: скачивание заблокировано сетью, VPN, фаерволом, антивирусом или нехваткой прав доступа.',
      integrity:
        'Причина: скачанный файл оказался повреждённым или не прошёл проверку целостности.',
      vm_boot_failed:
        'Образ рабочего пространства уже загружен, но виртуальная машина не смогла запуститься.',
      'vm-unavailable':
        'Причина: виртуальный компьютер не запущен или не смог стартовать, поэтому компонент пока нельзя установить.',
      unknown: 'Причина: загрузка завершилась с ошибкой и не дошла до конца.',
    },
    hints: {
      network: [
        'Проверьте подключение к интернету и отключите VPN или прокси, если они мешают загрузке.',
        'Нажмите «Повторить скачивание» — установка начнётся заново.',
      ],
      'disk-space': [
        'Освободите минимум 2–4 ГБ свободного места на диске.',
        'Либо перенесите хранилище виртуального компьютера на другой диск в разделе «Компьютер».',
      ],
      interrupted: [
        'Проверьте стабильность Wi-Fi или проводного соединения.',
        'Нажмите «Повторить скачивание» — загрузка продолжится с безопасной точки.',
      ],
      blocked: [
        'Проверьте настройки фаервола, антивируса, корпоративного прокси или VPN.',
        'Если система запрашивала права администратора, подтвердите запрос и повторите скачивание.',
      ],
      integrity: [
        'Нажмите «Повторить скачивание» — повреждённый файл будет автоматически заменён новым.',
        'Если ошибка повторяется, проверьте антивирус или нестабильный VPN.',
      ],
      vm_boot_failed: [
        'Нажмите «Повторить запуск» — заново скачивать образ не потребуется.',
        'Если ошибка повторится, откройте «Компьютер» и сбросьте рабочее пространство.',
      ],
      'vm-unavailable': [
        'Откройте раздел «Компьютер» и убедитесь, что рабочее пространство запущено.',
        'После запуска ВМ нажмите «Повторить скачивание».',
      ],
      unknown: [
        'Проверьте интернет и свободное место на диске, затем нажмите «Повторить скачивание».',
        'При повторении ошибки откройте «Технические детали» для диагностики.',
      ],
    },
    componentLabels: {
      workspace: {
        name: () => 'Рабочее пространство (ВМ)',
        unavailableImpact: () =>
          'Рабочее пространство не установлено, поэтому локальный компьютер, терминал и офлайн-инструменты ассистента сейчас недоступны.',
      },
      whisper: {
        name: () => 'Локальная диктовка (Whisper)',
        unavailableImpact: () =>
          'Голосовой движок Whisper не установлен, поэтому офлайн-диктовка речи сейчас недоступна.',
      },
      desktop: {
        name: () => 'Виртуальный рабочий стол',
        unavailableImpact: () =>
          'Компонент «Виртуальный рабочий стол» не установлен, поэтому просмотр экрана и управление рабочим столом ВМ сейчас недоступны.',
      },
      addon: {
        name: (custom) => custom?.trim() || 'Дополнительный компонент',
        unavailableImpact: (custom) =>
          `Компонент «${custom?.trim() || 'Дополнительный компонент'}» не установлен, поэтому эта функция сейчас недоступна.`,
      },
      'app-update': {
        name: () => 'Обновление Dictator',
        unavailableImpact: () =>
          'Обновление приложения не скачалось, поэтому новая версия пока не установлена.',
      },
    },
    titleTemplate: (name) => `Не удалось скачать: ${name}`,
  },
  en: {
    statusBadge: 'Download failed',
    retryLabel: 'Retry download',
    bootFailureStatusBadge: 'Startup failed',
    bootFailureRetryLabel: 'Retry startup',
    bootFailureTitleTemplate: (name) => `Failed to start: ${name}`,
    detailsLabel: 'Technical details',
    attemptPrefix: 'Attempt',
    reasonBadges: {
      network: 'No network',
      'disk-space': 'Low disk space',
      interrupted: 'Download interrupted',
      blocked: 'Blocked',
      integrity: 'Corrupted file',
      vm_boot_failed: 'VM startup failed',
      'vm-unavailable': 'VM not running',
      unknown: 'Download error',
    },
    reasonExplanations: {
      network: 'Cause: no internet connection or the download server is currently unreachable.',
      'disk-space': 'Cause: there is not enough free disk space to download and unpack this component.',
      interrupted: 'Cause: the connection dropped or timed out before the download finished.',
      blocked:
        'Cause: the download was blocked by a firewall, antivirus, VPN/proxy, or missing permissions.',
      integrity: 'Cause: the downloaded file was corrupted or failed the integrity check.',
      vm_boot_failed:
        'The workspace image is already downloaded, but the virtual machine failed to start.',
      'vm-unavailable':
        'Cause: the virtual computer is not running yet, so this component cannot be installed.',
      unknown: 'Cause: the download stopped unexpectedly before finishing.',
    },
    hints: {
      network: [
        'Check your internet connection and disable any VPN or proxy that may interfere.',
        'Click "Retry download" to start the download again.',
      ],
      'disk-space': [
        'Free at least 2–4 GB of disk space.',
        'Or move your workspace storage to another drive in the "Computer" section.',
      ],
      interrupted: [
        'Check that your Wi-Fi or wired connection is stable.',
        'Click "Retry download" to resume cleanly.',
      ],
      blocked: [
        'Check your firewall, antivirus, corporate proxy, or VPN settings.',
        'If the OS prompted for administrator permission, approve it and retry.',
      ],
      integrity: [
        'Click "Retry download" — the damaged file will be replaced automatically.',
        'If it repeats, check whether an antivirus or unstable VPN is altering downloads.',
      ],
      vm_boot_failed: [
        'Click "Retry startup" — the workspace image will not need to be downloaded again.',
        'If the error repeats, open "Computer" and reset the workspace.',
      ],
      'vm-unavailable': [
        'Open the "Computer" section and make sure your workspace VM is running.',
        'Once the VM is running, click "Retry download".',
      ],
      unknown: [
        'Check your internet connection and free disk space, then click "Retry download".',
        'Expand "Technical details" below if the issue persists.',
      ],
    },
    componentLabels: {
      workspace: {
        name: () => 'Workspace (Linux VM)',
        unavailableImpact: () =>
          'Your workspace did not finish downloading, so the local computer, terminal, and offline assistant tools are currently unavailable.',
      },
      whisper: {
        name: () => 'Local Voice Dictation (Whisper)',
        unavailableImpact: () =>
          'The Whisper voice engine is not installed, so offline speech dictation is currently unavailable.',
      },
      desktop: {
        name: () => 'Virtual Desktop',
        unavailableImpact: () =>
          'Virtual Desktop did not finish installing, so viewing and controlling the VM desktop is currently unavailable.',
      },
      addon: {
        name: (custom) => custom?.trim() || 'Add-on component',
        unavailableImpact: (custom) =>
          `"${custom?.trim() || 'This component'}" is not installed, so this feature is currently unavailable.`,
      },
      'app-update': {
        name: () => 'Dictator Update',
        unavailableImpact: () =>
          'The application update did not finish downloading, so the new version is not installed yet.',
      },
    },
    titleTemplate: (name) => `Could not download ${name}`,
  },
  uk: {
    statusBadge: 'Не завантажилось',
    retryLabel: 'Повторити завантаження',
    bootFailureStatusBadge: 'Помилка запуску',
    bootFailureRetryLabel: 'Повторити запуск',
    bootFailureTitleTemplate: (name) => `Не вдалося запустити: ${name}`,
    detailsLabel: 'Технічні деталі',
    attemptPrefix: 'Спроба',
    reasonBadges: {
      network: 'Немає мережі',
      'disk-space': 'Мало місця на диску',
      interrupted: 'Обрив завантаження',
      blocked: 'Блокування',
      integrity: 'Файл пошкоджено',
      vm_boot_failed: 'Помилка запуску ВМ',
      'vm-unavailable': 'ВМ не запущена',
      unknown: 'Помилка завантаження',
    },
    reasonExplanations: {
      network: 'Причина: немає підключення до інтернету або сервер завантаження недоступний.',
      'disk-space': 'Причина: на диску недостатньо вільного місця для завантаження та розпакування.',
      interrupted: 'Причина: з’єднання обірвалося або минув час очікування під час завантаження.',
      blocked: 'Причина: завантаження заблоковано фаєрволом, антивірусом, VPN/проксі або правами доступу.',
      integrity: 'Причина: завантажений файл пошкоджено або він не пройшов перевірку цілісності.',
      vm_boot_failed:
        'Образ робочого простору вже завантажено, але віртуальна машина не змогла запуститися.',
      'vm-unavailable': 'Причина: віртуальний комп’ютер не запущено, тому компонент поки неможливо встановити.',
      unknown: 'Причина: завантаження завершилося з помилкою і не дійшло до кінця.',
    },
    hints: {
      network: [
        'Перевірте підключення до інтернету та вимкніть VPN або проксі, якщо вони заважають.',
        'Натисніть «Повторити завантаження», щоб спробувати ще раз.',
      ],
      'disk-space': [
        'Звільніть щонайменше 2–4 ГБ на диску.',
        'Або перенесіть сховище віртуального комп’ютера на інший диск у розділі «Комп’ютер».',
      ],
      interrupted: [
        'Перевірте стабільність інтернет-з’єднання.',
        'Натисніть «Повторити завантаження».',
      ],
      blocked: [
        'Перевірте налаштування фаєрвола, антивіруса, проксі чи VPN.',
        'Підтвердьте запит прав адміністратора, якщо він з’явився, та повторіть завантаження.',
      ],
      integrity: [
        'Натисніть «Повторити завантаження» — пошкоджений файл буде замінено автоматично.',
        'Якщо помилка повторюється, перевірте антивірус або VPN.',
      ],
      vm_boot_failed: [
        'Натисніть «Повторити запуск» — повторно завантажувати образ не потрібно.',
        'Якщо помилка повториться, відкрийте «Комп’ютер» і скиньте робочий простір.',
      ],
      'vm-unavailable': [
        'Відкрийте розділ «Комп’ютер» і запустіть робочий простір.',
        'Після запуску ВМ натисніть «Повторити завантаження».',
      ],
      unknown: [
        'Перевірте інтернет і вільне місце на диску, потім натисніть «Повторити завантаження».',
        'Розгорніть «Технічні деталі», якщо помилка повторюється.',
      ],
    },
    componentLabels: {
      workspace: {
        name: () => 'Робочий простір (ВМ)',
        unavailableImpact: () =>
          'Робочий простір не встановлено, тому локальний комп’ютер і офлайн-інструменти зараз недоступні.',
      },
      whisper: {
        name: () => 'Локальна диктовка (Whisper)',
        unavailableImpact: () =>
          'Голосовий рушій Whisper не встановлено, тому офлайн-диктовка зараз недоступна.',
      },
      desktop: {
        name: () => 'Віртуальний робочий стіл',
        unavailableImpact: () =>
          'Компонент «Віртуальний робочий стіл» не встановлено, тому керування робочим столом ВМ зараз недоступне.',
      },
      addon: {
        name: (custom) => custom?.trim() || 'Додатковий компонент',
        unavailableImpact: (custom) =>
          `Компонент «${custom?.trim() || 'Додатковий компонент'}» не встановлено, тому ця функція зараз недоступна.`,
      },
      'app-update': {
        name: () => 'Оновлення Dictator',
        unavailableImpact: () =>
          'Оновлення застосунку не завантажилося, тому нова версія ще не встановлена.',
      },
    },
    titleTemplate: (name) => `Не вдалося завантажити: ${name}`,
  },
  es: {
    statusBadge: 'Error de descarga',
    retryLabel: 'Reintentar descarga',
    bootFailureStatusBadge: 'Error de inicio',
    bootFailureRetryLabel: 'Reintentar inicio',
    bootFailureTitleTemplate: (name) => `No se pudo iniciar: ${name}`,
    detailsLabel: 'Detalles técnicos',
    attemptPrefix: 'Intento',
    reasonBadges: {
      network: 'Sin conexión',
      'disk-space': 'Poco espacio en disco',
      interrupted: 'Descarga interrumpida',
      blocked: 'Bloqueado',
      integrity: 'Archivo dañado',
      vm_boot_failed: 'Error al iniciar la VM',
      'vm-unavailable': 'VM detenida',
      unknown: 'Error de descarga',
    },
    reasonExplanations: {
      network: 'Motivo: no hay conexión a internet o el servidor de descarga no está disponible.',
      'disk-space': 'Motivo: no hay suficiente espacio libre en el disco para descargar e instalar.',
      interrupted: 'Motivo: la conexión se interrumpió o agotó el tiempo de espera.',
      blocked: 'Motivo: la descarga fue bloqueada por el firewall, antivirus, VPN/proxy o permisos.',
      integrity: 'Motivo: el archivo descargado está dañado o no superó la verificación de integridad.',
      vm_boot_failed:
        'La imagen del espacio de trabajo ya está descargada, pero la máquina virtual no pudo iniciarse.',
      'vm-unavailable': 'Motivo: el equipo virtual no está en ejecución todavía.',
      unknown: 'Motivo: la descarga falló antes de completarse.',
    },
    hints: {
      network: [
        'Comprueba tu conexión a internet y desactiva VPN o proxy si interfieren.',
        'Pulsa «Reintentar descarga» para volver a intentarlo.',
      ],
      'disk-space': [
        'Libera al menos 2–4 GB de espacio en disco.',
        'O mueve el almacenamiento de la VM a otra unidad en «Equipo».',
      ],
      interrupted: [
        'Verifica la estabilidad de tu conexión.',
        'Pulsa «Reintentar descarga» para continuar.',
      ],
      blocked: [
        'Revisa el firewall, antivirus, proxy o VPN.',
        'Acepta los permisos de administrador si el sistema los solicita y reintenta.',
      ],
      integrity: [
        'Pulsa «Reintentar descarga» para reemplazar automáticamente el archivo dañado.',
        'Si persiste, revisa el antivirus o la conexión VPN.',
      ],
      vm_boot_failed: [
        'Pulsa «Reintentar inicio» — no será necesario volver a descargar la imagen.',
        'Si el error se repite, abre «Equipo» y restablece el espacio de trabajo.',
      ],
      'vm-unavailable': [
        'Abre «Equipo» e inicia el espacio de trabajo virtual.',
        'Luego pulsa «Reintentar descarga».',
      ],
      unknown: [
        'Comprueba tu conexión y el espacio en disco y pulsa «Reintentar descarga».',
        'Abre «Detalles técnicos» si el problema continúa.',
      ],
    },
    componentLabels: {
      workspace: {
        name: () => 'Espacio de trabajo (VM)',
        unavailableImpact: () =>
          'El espacio de trabajo no se descargó, por lo que las herramientas locales no están disponibles.',
      },
      whisper: {
        name: () => 'Dictado local (Whisper)',
        unavailableImpact: () =>
          'Whisper no está instalado, por lo que el dictado sin conexión no está disponible.',
      },
      desktop: {
        name: () => 'Escritorio virtual',
        unavailableImpact: () =>
          'El escritorio virtual no se instaló, por lo que esta función no está disponible ahora.',
      },
      addon: {
        name: (custom) => custom?.trim() || 'Componente adicional',
        unavailableImpact: (custom) =>
          `«${custom?.trim() || 'Este componente'}» no está instalado, por lo que esta función no está disponible.`,
      },
      'app-update': {
        name: () => 'Actualización de Dictator',
        unavailableImpact: () =>
          'La actualización no se descargó, por lo que la nueva versión aún no está instalada.',
      },
    },
    titleTemplate: (name) => `No se pudo descargar: ${name}`,
  },
  it: {
    statusBadge: 'Download non riuscito',
    retryLabel: 'Riprova download',
    bootFailureStatusBadge: 'Avvio non riuscito',
    bootFailureRetryLabel: 'Riprova avvio',
    bootFailureTitleTemplate: (name) => `Impossibile avviare: ${name}`,
    detailsLabel: 'Dettagli tecnici',
    attemptPrefix: 'Tentativo',
    reasonBadges: {
      network: 'Nessuna rete',
      'disk-space': 'Spazio insufficiente',
      interrupted: 'Download interrotto',
      blocked: 'Bloccato',
      integrity: 'File danneggiato',
      vm_boot_failed: 'Errore avvio VM',
      'vm-unavailable': 'VM non avviata',
      unknown: 'Errore download',
    },
    reasonExplanations: {
      network: 'Motivo: nessuna connessione internet o server di download non raggiungibile.',
      'disk-space': 'Motivo: spazio libero insufficiente su disco per scaricare e installare.',
      interrupted: 'Motivo: la connessione si è interrotta o è scaduta durante il download.',
      blocked: 'Motivo: download bloccato da firewall, antivirus, VPN/proxy o permessi.',
      integrity: 'Motivo: il file scaricato è danneggiato o non ha superato il controllo di integrità.',
      vm_boot_failed:
        'L’immagine dello spazio di lavoro è già stata scaricata, ma la macchina virtuale non è riuscita ad avviarsi.',
      'vm-unavailable': 'Motivo: il computer virtuale non è ancora in esecuzione.',
      unknown: 'Motivo: il download si è interrotto inaspettatamente.',
    },
    hints: {
      network: [
        'Controlla la connessione internet e disattiva eventuali VPN o proxy.',
        'Fai clic su «Riprova download».',
      ],
      'disk-space': [
        'Libera almeno 2–4 GB di spazio su disco.',
        'Oppure sposta l’archivio della VM nella sezione «Computer».',
      ],
      interrupted: [
        'Verifica la stabilità della connessione.',
        'Fai clic su «Riprova download».',
      ],
      blocked: [
        'Controlla firewall, antivirus, proxy o VPN.',
        'Conferma eventuali richieste di autorizzazione e riprova.',
      ],
      integrity: [
        'Fai clic su «Riprova download» per sostituire automaticamente il file danneggiato.',
        'Se il problema persiste, controlla antivirus o VPN.',
      ],
      vm_boot_failed: [
        'Fai clic su «Riprova avvio» — non sarà necessario scaricare di nuovo l’immagine.',
        'Se l’errore si ripete, apri «Computer» e ripristina lo spazio di lavoro.',
      ],
      'vm-unavailable': [
        'Apri «Computer» e avvia lo spazio di lavoro virtuale.',
        'Poi fai clic su «Riprova download».',
      ],
      unknown: [
        'Controlla rete e spazio su disco, poi fai clic su «Riprova download».',
        'Apri «Dettagli tecnici» se l’errore si ripete.',
      ],
    },
    componentLabels: {
      workspace: {
        name: () => 'Spazio di lavoro (VM)',
        unavailableImpact: () =>
          'Lo spazio di lavoro non è stato scaricato, quindi gli strumenti locali non sono disponibili.',
      },
      whisper: {
        name: () => 'Dettatura locale (Whisper)',
        unavailableImpact: () =>
          'Whisper non è installato, quindi la dettatura offline non è disponibile.',
      },
      desktop: {
        name: () => 'Desktop virtuale',
        unavailableImpact: () =>
          'Il desktop virtuale non è installato, quindi questa funzione non è disponibile.',
      },
      addon: {
        name: (custom) => custom?.trim() || 'Componente aggiuntivo',
        unavailableImpact: (custom) =>
          `«${custom?.trim() || 'Questo componente'}» non è installato, quindi questa funzione non è disponibile.`,
      },
      'app-update': {
        name: () => 'Aggiornamento Dictator',
        unavailableImpact: () =>
          'L’aggiornamento non è stato scaricato, quindi la nuova versione non è ancora installata.',
      },
    },
    titleTemplate: (name) => `Impossibile scaricare: ${name}`,
  },
  fa: {
    statusBadge: 'دانلود ناموفق',
    retryLabel: 'تلاش مجدد برای دانلود',
    bootFailureStatusBadge: 'خطای راه‌اندازی',
    bootFailureRetryLabel: 'تلاش مجدد برای راه‌اندازی',
    bootFailureTitleTemplate: (name) => `راه‌اندازی ناموفق: ${name}`,
    detailsLabel: 'جزئیات فنی',
    attemptPrefix: 'تلاش',
    reasonBadges: {
      network: 'عدم اتصال شبکه',
      'disk-space': 'کمبود فضای دیسک',
      interrupted: 'قطع شدن دانلود',
      blocked: 'مسدود شده',
      integrity: 'فایل خراب',
      vm_boot_failed: 'خطای راه‌اندازی ماشین مجازی',
      'vm-unavailable': 'ماشین مجازی خاموش است',
      unknown: 'خطای دانلود',
    },
    reasonExplanations: {
      network: 'دلیل: اتصال اینترنت برقرار نیست یا سرور دانلود در دسترس نیست.',
      'disk-space': 'دلیل: فضای خالی کافی در دیسک برای دانلود و نصب وجود ندارد.',
      interrupted: 'دلیل: اتصال در حین دانلود قطع شد یا زمان انتظار به پایان رسید.',
      blocked: 'دلیل: دانلود توسط فایروال، آنتی‌ویروس، VPN/پراکسی یا سطح دسترسی مسدود شده است.',
      integrity: 'دلیل: فایل دانلودشده خراب است یا بررسی صحت فایل ناموفق بود.',
      vm_boot_failed:
        'تصویر فضای کاری قبلاً دانلود شده است، اما ماشین مجازی نتوانست راه‌اندازی شود.',
      'vm-unavailable': 'دلیل: کامپیوتر مجازی هنوز روشن نیست و نصب ممکن نیست.',
      unknown: 'دلیل: دانلود پیش از تکمیل با خطا متوقف شد.',
    },
    hints: {
      network: [
        'اتصال اینترنت را بررسی کنید و در صورت تداخل، VPN یا پراکسی را موقتاً غیرفعال کنید.',
        'روی «تلاش مجدد برای دانلود» کلیک کنید.',
      ],
      'disk-space': [
        'حداقل ۲ تا ۴ گیگابایت فضا در دیسک آزاد کنید.',
        'یا محل ذخیره فضای کاری را در بخش «کامپیوتر» تغییر دهید.',
      ],
      interrupted: [
        'پایداری اتصال شبکه را بررسی کنید.',
        'روی «تلاش مجدد برای دانلود» کلیک کنید.',
      ],
      blocked: [
        'تنظیمات فایروال، آنتی‌ویروس، پراکسی یا VPN را بررسی کنید.',
        'در صورت درخواست دسترسی مدیر سیستم، آن را تأیید و دوباره تلاش کنید.',
      ],
      integrity: [
        'روی «تلاش مجدد برای دانلود» کلیک کنید تا فایل خراب به صورت خودکار جایگزین شود.',
        'در صورت تکرار، آنتی‌ویروس یا VPN را بررسی کنید.',
      ],
      vm_boot_failed: [
        'روی «تلاش مجدد برای راه‌اندازی» کلیک کنید — نیازی به دانلود مجدد تصویر نیست.',
        'در صورت تکرار خطا، بخش «کامپیوتر» را باز کرده و فضای کاری را بازنشانی کنید.',
      ],
      'vm-unavailable': [
        'بخش «کامپیوتر» را باز کرده و فضای کاری مجازی را روشن کنید.',
        'سپس روی «تلاش مجدد برای دانلود» کلیک کنید.',
      ],
      unknown: [
        'اینترنت و فضای خالی دیسک را بررسی کرده و دوباره تلاش کنید.',
        'در صورت تکرار خطا، «جزئیات فنی» را باز کنید.',
      ],
    },
    componentLabels: {
      workspace: {
        name: () => 'فضای کاری (ماشین مجازی)',
        unavailableImpact: () =>
          'فضای کاری دانلود نشده است، بنابراین ابزارهای محلی فعلاً در دسترس نیستند.',
      },
      whisper: {
        name: () => 'تایپ صوتی آفلاین (Whisper)',
        unavailableImpact: () =>
          'موتور صوتی Whisper نصب نشده است، بنابراین تایپ صوتی آفلاین فعلاً در دسترس نیست.',
      },
      desktop: {
        name: () => 'دسکتاپ مجازی',
        unavailableImpact: () =>
          'دسکتاپ مجازی نصب نشده است، بنابراین مشاهده و کنترل صفحه ماشین مجازی فعلاً ممکن نیست.',
      },
      addon: {
        name: (custom) => custom?.trim() || 'افزونه',
        unavailableImpact: (custom) =>
          `«${custom?.trim() || 'این افزونه'}» نصب نشده است، بنابراین این قابلیت فعلاً در دسترس نیست.`,
      },
      'app-update': {
        name: () => 'به‌روزرسانی Dictator',
        unavailableImpact: () =>
          'به‌روزرسانی برنامه دانلود نشد، بنابراین نسخه جدید هنوز نصب نشده است.',
      },
    },
    titleTemplate: (name) => `دانلود ناموفق: ${name}`,
  },
};

export function describeDownloadFailure(params: {
  readonly component: DownloadComponentKind;
  readonly componentName?: string;
  readonly rawError: string | null | undefined;
  readonly locale: SupportedLocale;
  readonly attemptCount?: number;
}): DownloadFailureExplanation {
  const copy = LOCALE_COPY[params.locale] ?? LOCALE_COPY.en;
  const reason = classifyDownloadError(params.rawError);
  const compMeta = copy.componentLabels[params.component] ?? copy.componentLabels.addon;
  const displayName = compMeta.name(params.componentName);
  const impact = compMeta.unavailableImpact(params.componentName);
  const reasonText = copy.reasonExplanations[reason];
  const trimmedRaw = (params.rawError ?? '').trim() || null;
  const attemptLabel =
    typeof params.attemptCount === 'number' && params.attemptCount > 0
      ? `${copy.attemptPrefix} ${params.attemptCount}`
      : null;

  const isVmBootFailed = reason === 'vm_boot_failed';
  const vmInternetDisabled = trimmedRaw?.toLowerCase().includes('vm internet is disabled');
  const summary = vmInternetDisabled
    ? trimmedRaw
    : isVmBootFailed
      ? reasonText
      : `${impact} ${reasonText}`;


  return {
    reason,
    statusBadge: isVmBootFailed ? copy.bootFailureStatusBadge : copy.statusBadge,
    reasonBadge: copy.reasonBadges[reason],
    title: isVmBootFailed
      ? copy.bootFailureTitleTemplate(displayName)
      : copy.titleTemplate(displayName),
    summary: summary ?? reasonText,
    hints: vmInternetDisabled ? [] : copy.hints[reason],
    retryLabel: isVmBootFailed ? copy.bootFailureRetryLabel : copy.retryLabel,
    detailsLabel: copy.detailsLabel,
    attemptLabel,
    rawError: trimmedRaw,
  };
}
