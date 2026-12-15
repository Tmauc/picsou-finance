import type { WhatsNewLocale } from './whats-new-latest'

/** Where the fork is described in full, migrations and merge procedure included. */
export const FORK_DOCUMENT_URL = 'https://github.com/Tmauc/picsou-finance/blob/mauc/FORK.md'

export const upstreamIssueUrl = (issue: number) =>
  `https://github.com/Cloeille/picsou-finance/issues/${issue}`

export interface ForkTheme {
  id: string
  title: Record<WhatsNewLocale, string>
  /** The same features, in the same order, in each language. */
  items: Record<WhatsNewLocale, string[]>
  /** For each item, in order, the upstream issue that asks for the same thing; null when none does. */
  upstream: (number | null)[]
}

/** What this fork adds to Picsou, by theme. Keep it in step with `FORK.md`. */
export const FORK_THEMES: readonly ForkTheme[] = [
  {
    id: 'couple',
    upstream: [null, 1284, null, null, null, null, null],
    title: {
      fr: 'Couple et compte joint',
      en: 'Couple and joint account',
      de: 'Paar und Gemeinschaftskonto',
      es: 'Pareja y cuenta conjunta',
    },
    items: {
      fr: [
        'Partage d’un compte courant ou d’un livret avec un membre de la famille, à 50 / 50 ou selon vos pourcentages.',
        'Budget, cashflow et récurrents calculés sur votre seule part des comptes partagés.',
        'Sélecteur Moi, Joint ou Foyer conservé d’une page à l’autre, et interrupteur pour les comptes hors patrimoine.',
        'Onglet Couple : dépenses mensuelles du compte joint, autonomie, versements comparés aux besoins.',
        'Simulateur de contribution à parts égales ou au prorata des revenus, et solde de chaque Tricount.',
        'Dépenses communes par catégorie pour tout le couple, le compte joint ou Tricount, sans compter deux fois la même.',
        'Vue famille : chaque compte partagé avec sa banque, son état, la part de son titulaire et le solde entier.',
      ],
      en: [
        'Share a current or savings account with a family member, 50 / 50 or with your own percentages.',
        'Budget, cashflow and recurring payments count only your part of shared accounts.',
        'A Me, Joint or Household selector kept from page to page, and a switch for accounts excluded from net worth.',
        'Couple tab: what the joint account costs per month, how long it lasts, what you pay in against what it needs.',
        'Contribution simulator, in equal parts or by income, and the balance of each Tricount.',
        'Shared spending by category for the whole couple, the joint account or Tricount, never counted twice.',
        'Family view: each shared account with its bank, its status, the holder’s part and the whole balance.',
      ],
      de: [
        'Ein Giro- oder Sparkonto mit einem Familienmitglied teilen, 50 / 50 oder nach eigenen Prozentsätzen.',
        'Budget, Cashflow und wiederkehrende Zahlungen zählen nur Ihren Anteil an geteilten Konten.',
        'Auswahl Ich, Gemeinsam oder Haushalt, die beim Seitenwechsel erhalten bleibt, und ein Schalter für Konten außerhalb des Vermögens.',
        'Tab Paar: monatliche Kosten des Gemeinschaftskontos, Reichweite, Einzahlungen im Vergleich zum Bedarf.',
        'Beitragssimulator zu gleichen Teilen oder nach Einkommen und der Saldo jedes Tricounts.',
        'Gemeinsame Ausgaben nach Kategorie für das ganze Paar, das Gemeinschaftskonto oder Tricount, nie doppelt gezählt.',
        'Familienansicht: jedes geteilte Konto mit Bank, Status, Anteil des Inhabers und gesamtem Saldo.',
      ],
      es: [
        'Compartir una cuenta corriente o de ahorro con un miembro de la familia, al 50 / 50 o con sus porcentajes.',
        'Presupuesto, flujo de caja y recurrentes calculados solo con su parte de las cuentas compartidas.',
        'Selector Yo, Conjunto u Hogar que se conserva de una página a otra, y un interruptor para las cuentas fuera del patrimonio.',
        'Pestaña Pareja: gasto mensual de la cuenta conjunta, autonomía y aportaciones frente a las necesidades.',
        'Simulador de aportación a partes iguales o según los ingresos, y saldo de cada Tricount.',
        'Gastos comunes por categoría de toda la pareja, de la cuenta conjunta o de Tricount, sin contarlos dos veces.',
        'Vista familiar: cada cuenta compartida con su banco, su estado, la parte del titular y el saldo completo.',
      ],
    },
  },
  {
    id: 'tricount',
    upstream: [null, null, null, null, null, null, null, null, null],
    title: { fr: 'Tricount', en: 'Tricount', de: 'Tricount', es: 'Tricount' },
    items: {
      fr: [
        'Connexion avec un simple lien de partage, sans mot de passe.',
        'Chaque dépense est rapprochée de votre transaction bancaire, même payée en partie en titres-restaurant, et seule votre part compte.',
        'Les dépenses payées par les autres arrivent sur un compte réservé au budget, hors patrimoine.',
        'Les remboursements sont neutralisés dans les deux sens, avec le détail de ce qu’ils soldent.',
        'Audit complet par onglets : à vérifier, liées, payées par les autres, remboursements, ignorées.',
        'Plusieurs transactions pour une même dépense : le montant restant guide vers le complément, et votre part s’applique à toutes.',
        'Un lien que vous défaites n’est plus jamais refait par la synchronisation ; virements, prélèvements et retraits ne sont plus liés d’office.',
        'Écarts de montant entre Tricount et la banque, triés entre ceux à vérifier et les achats partagés en partie.',
        'Un écart se corrige directement sur Tricount, un par un ou tous ceux sous un seuil, après un aperçu de ce qui change.',
      ],
      en: [
        'Connect with a sharing link, no password needed.',
        'Each expense is matched to your bank transaction, even when meal vouchers paid part of it, and only your part counts.',
        'What others paid for you goes to a budget-only account, outside net worth.',
        'Reimbursements are neutralised both ways, with the detail of what they settle.',
        'Full audit by tab: to review, linked, paid by others, reimbursements, ignored.',
        'Several transactions for one expense: what is left to match leads to the missing one, and your part applies to all of them.',
        'The sync never makes again a link you undid; transfers, direct debits and cash withdrawals are no longer linked on their own.',
        'Amount gaps between Tricount and the bank, sorted into those to check and purchases shared in part.',
        'A gap can be corrected right on Tricount, one at a time or all those under a limit, after a preview of what changes.',
      ],
      de: [
        'Verbindung über einen Freigabelink, ohne Passwort.',
        'Jede Ausgabe wird Ihrer Bankbuchung zugeordnet, auch wenn Essensgutscheine einen Teil bezahlt haben, und nur Ihr Anteil zählt.',
        'Was andere für Sie bezahlt haben, landet auf einem reinen Budgetkonto außerhalb des Vermögens.',
        'Rückzahlungen werden in beide Richtungen neutralisiert, mit Aufschlüsselung der beglichenen Beträge.',
        'Vollständige Prüfung nach Tabs: zu prüfen, verknüpft, von anderen bezahlt, Rückzahlungen, ignoriert.',
        'Mehrere Buchungen für eine Ausgabe: der offene Betrag führt zur fehlenden Buchung, und Ihr Anteil gilt für alle.',
        'Eine von Ihnen gelöste Verknüpfung stellt die Synchronisierung nie wieder her; Überweisungen, Lastschriften und Abhebungen werden nicht mehr automatisch verknüpft.',
        'Abweichungen zwischen Tricount und der Bank, getrennt nach zu prüfenden Beträgen und nur teilweise geteilten Einkäufen.',
        'Eine Abweichung lässt sich direkt auf Tricount korrigieren, einzeln oder alle unter einer Grenze, nach einer Vorschau der Änderungen.',
      ],
      es: [
        'Conexión con un enlace para compartir, sin contraseña.',
        'Cada gasto se asocia a su transacción bancaria, aunque una parte se pagara con vales de comida, y solo cuenta su parte.',
        'Lo que pagaron los demás va a una cuenta solo para el presupuesto, fuera del patrimonio.',
        'Los reembolsos se neutralizan en ambos sentidos, con el detalle de lo que saldan.',
        'Auditoría completa por pestañas: por revisar, vinculados, pagados por otros, reembolsos, ignorados.',
        'Varias transacciones para un mismo gasto: lo que queda por conciliar lleva a la que falta, y su parte se aplica a todas.',
        'La sincronización nunca repite un vínculo que usted deshizo; transferencias, adeudos y retiradas de efectivo ya no se vinculan solos.',
        'Diferencias entre Tricount y el banco, separadas entre las que hay que revisar y las compras compartidas en parte.',
        'Una diferencia se corrige directamente en Tricount, de una en una o todas las que no superen un límite, tras ver qué cambia.',
      ],
    },
  },
  {
    id: 'swile',
    upstream: [null, null, null, null, null, null],
    title: {
      fr: 'Swile (titres-restaurant)',
      en: 'Swile (meal vouchers)',
      de: 'Swile (Essensgutscheine)',
      es: 'Swile (vales de comida)',
    },
    items: {
      fr: [
        'Connexion par e-mail et mot de passe avec le code reçu par e-mail, ou avec un jeton de session.',
        'Import d’un export JSON ou CSV, sans doublon.',
        'Historique complet, et seule la part payée en titres-restaurant est retenue quand votre carte a réglé le reste.',
        'Solde réel : titres-restaurant et cagnottes cadeaux additionnés à chaque synchronisation.',
        'Compte réservé au budget, jamais compté dans votre patrimoine.',
        'Détail par portefeuille : solde, montant utilisable aujourd’hui et date d’expiration, signalée à moins de 60 jours.',
      ],
      en: [
        'Log in with e-mail, password and the code sent by e-mail, or with a session token.',
        'Import a JSON or CSV export, without duplicates.',
        'Full history, and only the voucher part is kept when your card paid the rest.',
        'The real balance: meal vouchers and gift allowances added up at each sync.',
        'A budget-only account, never counted in your net worth.',
        'Each wallet on its own: balance, what can be spent today and expiry date, flagged under 60 days.',
      ],
      de: [
        'Anmeldung mit E-Mail, Passwort und dem per E-Mail erhaltenen Code oder mit einem Sitzungstoken.',
        'Import einer JSON- oder CSV-Datei ohne Duplikate.',
        'Vollständiger Verlauf, und nur der Gutscheinanteil zählt, wenn Ihre Karte den Rest bezahlt hat.',
        'Der tatsächliche Saldo: Essensgutscheine und Geschenkguthaben, bei jeder Synchronisierung addiert.',
        'Ein reines Budgetkonto, das nie zum Vermögen zählt.',
        'Jedes Guthaben einzeln: Saldo, heute verfügbarer Betrag und Ablaufdatum, hervorgehoben unter 60 Tagen.',
      ],
      es: [
        'Acceso con correo, contraseña y el código recibido por correo, o con un token de sesión.',
        'Importación de un archivo JSON o CSV, sin duplicados.',
        'Historial completo, y solo se guarda la parte pagada con vales cuando su tarjeta pagó el resto.',
        'El saldo real: vales de comida y saldos de regalo sumados en cada sincronización.',
        'Una cuenta solo para el presupuesto, que nunca cuenta en su patrimonio.',
        'Cada monedero por separado: saldo, importe disponible hoy y fecha de caducidad, señalada a menos de 60 días.',
      ],
    },
  },
  {
    id: 'budget',
    upstream: [null, null, null, null, null, 1284, null, null],
    title: {
      fr: 'Budget, récurrents et prévisionnel',
      en: 'Budget, recurring payments and forecast',
      de: 'Budget, wiederkehrende Zahlungen und Prognose',
      es: 'Presupuesto, recurrentes y previsión',
    },
    items: {
      fr: [
        'Recherche au clavier dans toutes les listes de catégories, sans tenir compte des accents.',
        'Périodes Tout et personnalisée, conservées pendant la navigation.',
        'Reste à vivre par jour, double taux d’épargne et huit premiers marchands.',
        'Solde prévu sur 12 mois, avec une alerte sous votre seuil de sécurité.',
        'Calendrier des échéances, hausses de prix, renouvellements proches et charges annuelles lissées.',
        'Part personnelle réglable sur chaque transaction, logos des marchands et récurrents ignorés repliés.',
        'Barre unique pour les onglets, la portée et la période, et des enveloppes propres à chaque portée.',
        'Enveloppes fixes suivies par statut, enveloppes variables avec un repère du jour, et report du reste au mois suivant.',
      ],
      en: [
        'Type to search every category list, accents ignored.',
        'All-time and custom periods, kept while you browse.',
        'What is left to spend per day, two savings rates and your eight largest merchants.',
        'Balance forecast over 12 months, with an alert under your safety threshold.',
        'Calendar of due dates, price rises, upcoming renewals and smoothed yearly charges.',
        'Your own share on any transaction, merchant logos, and ignored recurring payments folded away.',
        'One toolbar for the tabs, the scope and the period, and separate envelopes for each scope.',
        'Fixed envelopes followed by status, flexible ones with a mark for today, and the leftover carried into the next month.',
      ],
      de: [
        'Suche per Tastatur in allen Kategorielisten, Akzente werden ignoriert.',
        'Gesamter Zeitraum und eigener Zeitraum, die beim Navigieren erhalten bleiben.',
        'Verfügbarer Betrag pro Tag, zwei Sparquoten und Ihre acht größten Händler.',
        'Saldoprognose über 12 Monate mit Warnung unter Ihrer Sicherheitsschwelle.',
        'Kalender der Fälligkeiten, Preiserhöhungen, anstehende Verlängerungen und geglättete Jahreskosten.',
        'Eigener Anteil je Buchung, Händlerlogos und eingeklappte ignorierte Zahlungen.',
        'Eine Leiste für Tabs, Umfang und Zeitraum sowie eigene Envelopes je Umfang.',
        'Fixe Envelopes mit Status, variable mit einer Markierung für heute, und Übertrag des Rests in den nächsten Monat.',
      ],
      es: [
        'Búsqueda con el teclado en todas las listas de categorías, sin tener en cuenta los acentos.',
        'Periodos completo y personalizado, que se conservan al navegar.',
        'Lo que queda por día, dos tasas de ahorro y sus ocho comercios principales.',
        'Saldo previsto a 12 meses, con un aviso por debajo de su umbral de seguridad.',
        'Calendario de vencimientos, subidas de precio, renovaciones próximas y cargos anuales repartidos.',
        'Su parte en cada transacción, logotipos de comercios y recurrentes ignorados plegados.',
        'Una sola barra para las pestañas, el ámbito y el periodo, y envelopes propios de cada ámbito.',
        'Envelopes fijos con su estado, variables con una marca del día, y traslado de lo que queda al mes siguiente.',
      ],
    },
  },
  {
    id: 'wealth',
    upstream: [1277, null, 1281, null, null, null, null],
    title: {
      fr: 'Connecteurs et patrimoine',
      en: 'Connectors and net worth',
      de: 'Konnektoren und Vermögen',
      es: 'Conectores y patrimonio',
    },
    items: {
      fr: [
        'Épargne salariale Amundi : portail Amundi-TC en plus du portail habituel.',
        'Comptes réservés au budget, exclus du patrimoine, de son historique et de la vue famille.',
        'Plus de moins-value affichée avant la date d’achat d’un bien immobilier.',
        'Comptes en pause, fermés ou archivés : un compte fermé garde son historique et quitte les totaux du jour.',
        'Carte Dettes : capital, intérêts et assurance de chaque mensualité, et coût du crédit à ce jour.',
        'Plus-value immobilière dans l’historique du patrimoine, calculée sur le coût d’achat, frais et travaux compris.',
        'Attribution du patrimoine entre épargne, capital remboursé et marchés, et simulateur d’indépendance financière pour vous ou le foyer.',
      ],
      en: [
        'Amundi employee savings: the Amundi-TC portal next to the usual one.',
        'Budget-only accounts, left out of net worth, its history and the family view.',
        'No loss shown before the purchase date of a property any more.',
        'Paused, closed or archived accounts: a closed one keeps its history and leaves today’s totals.',
        'Debts card: principal, interest and insurance of each monthly payment, and the cost of the loan so far.',
        'Property gains in the net-worth history, measured against the purchase cost, fees and works included.',
        'Net worth changes split between savings, loan principal and markets, and a financial independence simulator for you or the household.',
      ],
      de: [
        'Amundi-Mitarbeitersparen: das Portal Amundi-TC neben dem üblichen Portal.',
        'Reine Budgetkonten, ausgenommen von Vermögen, Verlauf und Familienansicht.',
        'Kein Verlust mehr vor dem Kaufdatum einer Immobilie.',
        'Pausierte, geschlossene oder archivierte Konten: ein geschlossenes behält seinen Verlauf und verlässt die heutigen Summen.',
        'Schuldenkarte: Tilgung, Zinsen und Versicherung jeder Monatsrate und die bisherigen Kreditkosten.',
        'Immobiliengewinn im Vermögensverlauf, gemessen an den Kaufkosten samt Nebenkosten und Arbeiten.',
        'Vermögensänderung aufgeteilt in Ersparnis, Tilgung und Märkte, und ein Simulator zur finanziellen Unabhängigkeit für Sie oder den Haushalt.',
      ],
      es: [
        'Ahorro salarial Amundi: el portal Amundi-TC además del habitual.',
        'Cuentas solo para el presupuesto, excluidas del patrimonio, de su historial y de la vista familiar.',
        'Ya no se muestra una pérdida antes de la fecha de compra de un inmueble.',
        'Cuentas en pausa, cerradas o archivadas: una cerrada conserva su historial y sale de los totales de hoy.',
        'Tarjeta Deudas: capital, intereses y seguro de cada cuota, y el coste del préstamo hasta hoy.',
        'Plusvalía inmobiliaria en el historial del patrimonio, medida sobre el coste de compra, gastos y obras incluidos.',
        'Evolución del patrimonio repartida entre ahorro, capital amortizado y mercados, y un simulador de independencia financiera para usted o el hogar.',
      ],
    },
  },
  {
    id: 'fixes',
    upstream: [1280, 1268, 1058, 1272, 1284],
    title: {
      fr: 'Corrections',
      en: 'Fixes',
      de: 'Korrekturen',
      es: 'Correcciones',
    },
    items: {
      fr: [
        'Les transactions Enable Banking suivent vos règles de catégories dès leur import.',
        'L’alerte de concentration immobilière se fonde sur la valeur nette des crédits.',
        'La période Tout montre l’historique entier des comptes et des objectifs.',
        'La barre de navigation reste collée en bas de l’écran sur iPhone.',
        'Un remboursement vient en déduction de sa catégorie de dépense.',
      ],
      en: [
        'Enable Banking transactions follow your category rules as soon as they are imported.',
        'The real estate concentration alert uses the value net of loans.',
        'The All period shows the full history of accounts and goals.',
        'The navigation bar stays at the bottom of the screen on iPhone.',
        'A refund is deducted from its expense category.',
      ],
      de: [
        'Enable-Banking-Buchungen folgen Ihren Kategorieregeln schon beim Import.',
        'Die Warnung zur Immobilienkonzentration nutzt den Wert abzüglich der Kredite.',
        'Der Zeitraum Alles zeigt den ganzen Verlauf von Konten und Zielen.',
        'Die Navigationsleiste bleibt auf dem iPhone am unteren Bildschirmrand.',
        'Eine Erstattung wird von ihrer Ausgabenkategorie abgezogen.',
      ],
      es: [
        'Las transacciones de Enable Banking siguen sus reglas de categorías desde la importación.',
        'La alerta de concentración inmobiliaria usa el valor neto de préstamos.',
        'El periodo Todo muestra el historial completo de cuentas y objetivos.',
        'La barra de navegación se mantiene en la parte inferior de la pantalla en iPhone.',
        'Un reembolso se descuenta de su categoría de gasto.',
      ],
    },
  },
]
