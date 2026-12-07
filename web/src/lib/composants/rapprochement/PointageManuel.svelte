<!--
	Pointage manuel et partiel d'un compte de trésorerie : lignes de relevé à gauche (avec les suggestions du
	serveur), lignes d'écriture validées à droite ; on choisit des lignes des deux côtés, éventuellement un
	montant par lien, et le serveur pointe.

	Le serveur décide de tout : même compte, signe, résiduel, somme égale des deux côtés sans tolérance, refus.
	La somme affichée n'est qu'un repère de lecture. Les suggestions (certain, probable, possible, à justifier :
	spec §9.4) ne pointent JAMAIS seules : « Utiliser » pré-sélectionne les deux lignes, l'utilisateur pointe.
	Le pointage ne touche aucune écriture validée : ajout seul, la correction est une rupture.

	Choix d'ergonomie : deux colonnes (relevé, écritures) et sélection multiple des deux côtés, comme l'écran de
	rapprochement d'OCA (`account_reconcile_oca/views/account_bank_statement_line.xml:5-9`, vue `kanban` de
	rapprochement) ; reliquat par ligne comme l'origine de relevé de Tryton (`account_statement/view/
	statement_origin_form.xml:15-18`, `amount` et `pending_amount`) ; montant par lien : choix Sigma (ADR 0034,
	amendement du pointage partiel).
-->
<script lang="ts">
	import { ErreurApi } from '#lib/api/erreurs.ts';
	import {
		lireLignesComptables,
		lireSuggestions,
		pointer,
		type Candidat,
		type LigneComptable,
		type PageLignesComptables,
		type PageSuggestions,
		type PointageCree,
		type Suggestion
	} from '#lib/api/rapprochement.ts';
	import type { Uuid } from '#lib/api/types.ts';
	import { api } from '#lib/application.ts';
	import MessageMetier from '#lib/composants/MessageMetier.svelte';
	import TexteReleve from '#lib/composants/releves/TexteReleve.svelte';
	import { afficherDate } from '#lib/dates.ts';
	import { afficherMontant } from '#lib/editions-affichage.ts';
	import { basculer } from '#lib/lettrage.ts';
	import { diagnostiquerMontant } from '#lib/montants.ts';
	import {
		absolu,
		cleEcriture,
		corpsDepuisSelection,
		ecartPointage,
		estPartiel,
		libelleNiveau,
		montantsRestants,
		selectionRestante,
		ligneDuCandidat,
		messageAvertissementRapprochement
	} from '#lib/rapprochement.ts';
	import type { Regional } from '#lib/regional.ts';
	import '#lib/styles/editions.css';
	import { tick, untrack } from 'svelte';

	interface Props {
		cabinet: Uuid;
		dossier: Uuid;
		compte: Uuid;
		suggestions: PageSuggestions;
		comptables: PageLignesComptables;
		regional: Regional;
		/** Masquage seulement : le serveur refuse hors des rôles admis. */
		peutPointer: boolean;
		onmaj: () => void;
	}

	let { cabinet, dossier, compte, suggestions, comptables, regional, peutPointer, onmaj }: Props =
		$props();

	// Composant recréé pour chaque compte (`{#key}` de la page).
	// svelte-ignore state_referenced_locally
	let lignesReleve = $state<Suggestion[]>([...suggestions.lignes]);
	// svelte-ignore state_referenced_locally
	let curseurReleve = $state<string | null>(suggestions.suivant);
	// svelte-ignore state_referenced_locally
	let tronques = $state(suggestions.candidats_tronques);
	// svelte-ignore state_referenced_locally
	let lignesEcriture = $state<LigneComptable[]>([...comptables.lignes]);
	// svelte-ignore state_referenced_locally
	let curseurEcriture = $state<string | null>(comptables.suivant);
	// La page relit les deux listes après une mutation faite ailleurs (rupture, propositions validées) ou ici :
	// l'état copié suit les nouvelles données, sans garder une ligne qui n'existe plus.
	$effect(() => {
		lignesReleve = [...suggestions.lignes];
		curseurReleve = suggestions.suivant;
		tronques = suggestions.candidats_tronques;
		lignesEcriture = [...comptables.lignes];
		curseurEcriture = comptables.suivant;
		const cles = [
			...suggestions.lignes.map((s) => s.ligne.id),
			...comptables.lignes.map(cleEcriture)
		];
		selReleve = selectionRestante(
			untrack(() => selReleve),
			cles
		);
		selEcriture = selectionRestante(
			untrack(() => selEcriture),
			cles
		);
		montants = montantsRestants(
			untrack(() => montants),
			cles
		);
	});
	let selReleve = $state<Set<string>>(new Set());
	let selEcriture = $state<Set<string>>(new Set());
	/** Montant de lien saisi par ligne (clé de la ligne) ; vide : tout le résiduel. */
	let montants = $state<Record<string, string>>({});
	let enCours = $state(false);
	let erreur = $state<ErreurApi | null>(null);
	let erreurLecture = $state<ErreurApi | null>(null);
	let resultat = $state<PointageCree | null>(null);
	let probleme = $state<string | null>(null);
	let zone = $state<HTMLElement>();

	const choisiesReleve = $derived(lignesReleve.filter((s) => selReleve.has(s.ligne.id)));
	const choisiesEcriture = $derived(lignesEcriture.filter((l) => selEcriture.has(cleEcriture(l))));

	/** Montant saisi lisible (positif), ou `undefined` : tout le résiduel. */
	function lu(cle: string): string | undefined {
		const saisie = (montants[cle] ?? '').trim();
		if (saisie === '') return undefined;
		const l = diagnostiquerMontant(saisie, regional);
		return l.ok ? l.montant : undefined;
	}
	const illisible = (cle: string): boolean => {
		const saisie = (montants[cle] ?? '').trim();
		return saisie !== '' && !diagnostiquerMontant(saisie, regional).ok;
	};

	const ecart = $derived(
		ecartPointage(
			choisiesReleve.map((s) => ({ residuel: s.ligne.residuel, montant: lu(s.ligne.id) })),
			choisiesEcriture.map((l) => ({ residuel: l.residuel, montant: lu(cleEcriture(l)) }))
		)
	);
	const partiel = $derived(
		choisiesReleve.some((s) =>
			estPartiel({ residuel: s.ligne.residuel, montant: lu(s.ligne.id) })
		) ||
			choisiesEcriture.some((l) =>
				estPartiel({ residuel: l.residuel, montant: lu(cleEcriture(l)) })
			)
	);

	async function relire(): Promise<void> {
		erreurLecture = null;
		try {
			const [s, c] = await Promise.all([
				lireSuggestions(api, cabinet, dossier, compte),
				lireLignesComptables(api, cabinet, dossier, compte)
			]);
			lignesReleve = s.lignes;
			curseurReleve = s.suivant;
			tronques = s.candidats_tronques;
			lignesEcriture = c.lignes;
			curseurEcriture = c.suivant;
			selReleve = new Set();
			selEcriture = new Set();
			montants = {};
		} catch (e) {
			if (!(e instanceof ErreurApi)) throw e;
			erreurLecture = e;
		}
	}

	async function suiteReleve(): Promise<void> {
		if (curseurReleve === null || enCours) return;
		enCours = true;
		try {
			const p = await lireSuggestions(api, cabinet, dossier, compte, curseurReleve);
			const vues = new Set(lignesReleve.map((s) => s.ligne.id));
			lignesReleve = [...lignesReleve, ...p.lignes.filter((s) => !vues.has(s.ligne.id))];
			curseurReleve = p.suivant;
			tronques = tronques || p.candidats_tronques;
		} catch (e) {
			if (!(e instanceof ErreurApi)) throw e;
			erreurLecture = e;
		} finally {
			enCours = false;
		}
	}

	async function suiteEcriture(): Promise<void> {
		if (curseurEcriture === null || enCours) return;
		enCours = true;
		try {
			const p = await lireLignesComptables(api, cabinet, dossier, compte, curseurEcriture);
			const vues = new Set(lignesEcriture.map(cleEcriture));
			lignesEcriture = [...lignesEcriture, ...p.lignes.filter((l) => !vues.has(cleEcriture(l)))];
			curseurEcriture = p.suivant;
		} catch (e) {
			if (!(e instanceof ErreurApi)) throw e;
			erreurLecture = e;
		} finally {
			enCours = false;
		}
	}

	/** Reprend un candidat : sélectionne la ligne de relevé et la ligne d'écriture, montant partiel si le serveur le propose. */
	function utiliser(s: Suggestion, c: Candidat): void {
		const ecriture = ligneDuCandidat(c, lignesEcriture);
		if (ecriture === null) return;
		selReleve = new Set([s.ligne.id]);
		selEcriture = new Set([cleEcriture(ecriture)]);
		const propose = absolu(c.montant_propose);
		const nouveaux: Record<string, string> = {};
		if (estPartiel({ residuel: s.ligne.residuel, montant: propose }))
			nouveaux[s.ligne.id] = propose;
		if (estPartiel({ residuel: ecriture.residuel, montant: propose })) {
			nouveaux[cleEcriture(ecriture)] = propose;
		}
		montants = nouveaux;
		resultat = null;
		erreur = null;
	}

	async function pointerSelection(): Promise<void> {
		erreur = null;
		resultat = null;
		probleme = null;
		if (enCours) return;
		if (choisiesReleve.length === 0 || choisiesEcriture.length === 0) {
			probleme = 'Choisissez au moins une ligne de relevé et une ligne d’écriture.';
			return;
		}
		if (
			choisiesReleve.some((s) => illisible(s.ligne.id)) ||
			choisiesEcriture.some((l) => illisible(cleEcriture(l)))
		) {
			probleme = 'Un montant de lien n’est pas lisible (nombre de décimales de la devise).';
			return;
		}
		enCours = true;
		try {
			resultat = await pointer(
				api,
				cabinet,
				dossier,
				compte,
				corpsDepuisSelection(
					choisiesReleve.map((s) => ({ ligne: s.ligne, montant: lu(s.ligne.id) })),
					choisiesEcriture.map((l) => ({ ligne: l, montant: lu(cleEcriture(l)) }))
				)
			);
			await relire();
			onmaj();
		} catch (e) {
			if (!(e instanceof ErreurApi)) throw e;
			erreur = e;
			// Résiduel dépassé, ligne déjà pointée : les lignes affichées sont périmées.
			if (e.statut === 409) await relire();
		} finally {
			enCours = false;
		}
		await tick();
		zone?.focus();
	}
</script>

<section aria-labelledby="titre-pointage">
	<h2 id="titre-pointage">Pointage</h2>
	<p class="aide">
		Choisissez des lignes de relevé et des lignes d’écriture dont les montants se compensent. Le
		serveur contrôle le pointage (même compte, somme égale des deux côtés, résiduels) et le refuse
		sinon. Un pointage partiel s’obtient en saisissant un montant plus petit que le résiduel. Les
		suggestions ne pointent rien seules.
	</p>

	<div bind:this={zone} tabindex="-1" aria-live="polite">
		{#if erreur}<MessageMetier {erreur} contexte="Le pointage n’a pas été enregistré." />{/if}
		{#if probleme}
			<div id="pointage-probleme" class="message message-erreur" role="alert">
				<p>{probleme}</p>
			</div>
		{/if}
		{#if erreurLecture}
			<MessageMetier erreur={erreurLecture} contexte="Les lignes n’ont pas pu être relues." />
		{/if}
		{#if resultat}
			<div class="message message-succes" role="status">
				<p>
					Pointage n° {resultat.rang} enregistré le {afficherDate(resultat.date, regional)} pour
					{afficherMontant(resultat.montant, regional)}
					{regional.devise}
					{resultat.partiel
						? '(partiel : au moins une ligne garde un résiduel)'
						: '(les lignes sont soldées)'}.
				</p>
			</div>
			{#each resultat.avertissements as a (a)}
				<div class="message message-avertissement" role="status">
					<p>{messageAvertissementRapprochement(a)}</p>
				</div>
			{/each}
		{/if}
	</div>

	{#if peutPointer}
		<div class="message" role="status" aria-live="polite" id="ecart-pointage">
			<p>
				{choisiesReleve.length} ligne(s) de relevé, {choisiesEcriture.length} ligne(s) d’écriture : relevé
				{afficherMontant(ecart.releve, regional)}, écritures {afficherMontant(
					ecart.ecritures,
					regional
				)}
				({regional.devise}).
				{#if choisiesReleve.length > 0 && choisiesEcriture.length > 0}
					{ecart.equilibre
						? 'Les deux côtés sont égaux.'
						: `Différence : ${afficherMontant(ecart.difference, regional)} ${regional.devise}.`}
					{partiel ? ' Pointage partiel.' : ''}
				{/if}
			</p>
			<p class="aide">
				Repère de lecture seulement : le serveur recalcule et refuse un pointage déséquilibré.
			</p>
		</div>
		<div class="barre-actions">
			<button
				type="button"
				class="bouton"
				disabled={enCours || choisiesReleve.length === 0 || choisiesEcriture.length === 0}
				aria-describedby="ecart-pointage"
				onclick={pointerSelection}
			>
				Pointer les lignes choisies
			</button>
			<button
				type="button"
				class="bouton bouton-secondaire"
				disabled={enCours || (selReleve.size === 0 && selEcriture.size === 0)}
				onclick={() => {
					selReleve = new Set();
					selEcriture = new Set();
					montants = {};
				}}
			>
				Vider la sélection
			</button>
		</div>
	{/if}

	<h3>Lignes de relevé à pointer</h3>
	{#if lignesReleve.length === 0}
		<p>
			Aucune ligne de relevé à pointer : toutes sont pointées en totalité, ou aucun relevé n’est
			importé.
		</p>
	{:else}
		<div class="defilement" role="region" aria-label="Lignes de relevé à pointer">
			<table class="table-edition">
				<caption>
					Lignes de relevé non entièrement pointées ({regional.devise}) : positif = entrée d’argent
				</caption>
				<thead>
					<tr>
						{#if peutPointer}<th scope="col"><span class="sr-only">Choisir</span></th>{/if}
						<th scope="col">Date</th>
						<th scope="col">Libellé</th>
						<th scope="col" class="num">Montant</th>
						<th scope="col" class="num">Résiduel</th>
						<th scope="col">Suggestion</th>
						{#if peutPointer}<th scope="col">Montant du lien</th>{/if}
					</tr>
				</thead>
				<tbody>
					{#each lignesReleve as s (s.ligne.id)}
						<tr>
							{#if peutPointer}
								<td>
									<input
										type="checkbox"
										aria-label={`Choisir la ligne de relevé du ${afficherDate(s.ligne.date, regional)}`}
										checked={selReleve.has(s.ligne.id)}
										onchange={() => (selReleve = basculer(selReleve, s.ligne.id))}
									/>
								</td>
							{/if}
							<td>{afficherDate(s.ligne.date, regional)}</td>
							<td>
								<TexteReleve texte={s.ligne.libelle} alertes={s.ligne.alertes} champ="libelle" />
								{#if s.ligne.reference !== null}
									<br /><span class="aide">
										<TexteReleve
											texte={s.ligne.reference}
											alertes={s.ligne.alertes}
											champ="reference"
										/>
									</span>
								{/if}
							</td>
							<td class="num">{afficherMontant(s.ligne.montant, regional)}</td>
							<td class="num">{afficherMontant(s.ligne.residuel, regional)}</td>
							<td>
								<span class="badge">{libelleNiveau(s.niveau)}</span>
								{#each s.candidats as c (cleEcriture(c))}
									<div>
										{libelleNiveau(c.niveau)} : <span class="mono">{c.numero}</span>, ligne {c.position},
										{afficherDate(c.date, regional)},
										{afficherMontant(c.montant_propose, regional)}
										{#if peutPointer}
											<button
												type="button"
												class="bouton bouton-secondaire"
												disabled={ligneDuCandidat(c, lignesEcriture) === null}
												onclick={() => utiliser(s, c)}
											>
												Utiliser
											</button>
										{/if}
									</div>
								{/each}
							</td>
							{#if peutPointer}
								<td>
									{#if selReleve.has(s.ligne.id)}
										<label class="sr-only" for={`lien-${s.ligne.id}`}>
											Montant du lien de la ligne de relevé (vide : tout le résiduel)
										</label>
										<input
											id={`lien-${s.ligne.id}`}
											type="text"
											inputmode="decimal"
											placeholder="Tout le résiduel"
											bind:value={montants[s.ligne.id]}
											aria-invalid={illisible(s.ligne.id) ? 'true' : undefined}
											aria-describedby={probleme ? 'pointage-probleme' : undefined}
											autocomplete="off"
										/>
									{/if}
								</td>
							{/if}
						</tr>
					{/each}
				</tbody>
			</table>
		</div>
		{#if tronques}
			<p class="aide">
				Les candidats sont limités par l’instance : certaines suggestions peuvent manquer, la
				sélection manuelle reste possible.
			</p>
		{/if}
		{#if curseurReleve !== null}
			<p>
				<button
					type="button"
					class="bouton bouton-secondaire"
					disabled={enCours}
					onclick={suiteReleve}
				>
					Charger la suite des lignes de relevé
				</button>
			</p>
		{/if}
	{/if}

	<h3>Lignes d’écriture à pointer</h3>
	{#if lignesEcriture.length === 0}
		<p>Aucune ligne d’écriture validée à pointer sur ce compte.</p>
	{:else}
		<div class="defilement" role="region" aria-label="Lignes d’écriture à pointer">
			<table class="table-edition">
				<caption>
					Lignes d’écriture validées non entièrement pointées ({regional.devise}) : positif = débit
				</caption>
				<thead>
					<tr>
						{#if peutPointer}<th scope="col"><span class="sr-only">Choisir</span></th>{/if}
						<th scope="col">Date</th>
						<th scope="col">Écriture</th>
						<th scope="col">N°</th>
						<th scope="col">Libellé</th>
						<th scope="col" class="num">Montant</th>
						<th scope="col" class="num">Résiduel</th>
						{#if peutPointer}<th scope="col">Montant du lien</th>{/if}
					</tr>
				</thead>
				<tbody>
					{#each lignesEcriture as l (cleEcriture(l))}
						<tr>
							{#if peutPointer}
								<td>
									<input
										type="checkbox"
										aria-label={`Choisir la ligne ${l.position} de l’écriture ${l.numero}`}
										checked={selEcriture.has(cleEcriture(l))}
										onchange={() => (selEcriture = basculer(selEcriture, cleEcriture(l)))}
									/>
								</td>
							{/if}
							<td>{afficherDate(l.date, regional)}</td>
							<td class="mono">{l.numero}</td>
							<td>{l.position}</td>
							<td><bdi>{l.libelle}</bdi></td>
							<td class="num">{afficherMontant(l.montant, regional)}</td>
							<td class="num">{afficherMontant(l.residuel, regional)}</td>
							{#if peutPointer}
								<td>
									{#if selEcriture.has(cleEcriture(l))}
										<label class="sr-only" for={`lien-${cleEcriture(l)}`}>
											Montant du lien de la ligne d’écriture (vide : tout le résiduel)
										</label>
										<input
											id={`lien-${cleEcriture(l)}`}
											type="text"
											inputmode="decimal"
											placeholder="Tout le résiduel"
											bind:value={montants[cleEcriture(l)]}
											aria-invalid={illisible(cleEcriture(l)) ? 'true' : undefined}
											aria-describedby={probleme ? 'pointage-probleme' : undefined}
											autocomplete="off"
										/>
									{/if}
								</td>
							{/if}
						</tr>
					{/each}
				</tbody>
			</table>
		</div>
		{#if curseurEcriture !== null}
			<p>
				<button
					type="button"
					class="bouton bouton-secondaire"
					disabled={enCours}
					onclick={suiteEcriture}
				>
					Charger la suite des lignes d’écriture
				</button>
			</p>
		{/if}
	{/if}
</section>
