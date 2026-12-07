<!--
	Prélèvements d'un import de relevé : lignes reconnues par une règle, contrôle du calcul, proposition de
	brouillon et propositions déjà faites.

	Le serveur LIT chaque montant sur le relevé et n'en recalcule aucun : le calcul (taux, plafond avant arrondi,
	assiette, exonération) sert de CONTRÔLE à partir de la version des paramètres fiscaux de la date de l'opération ;
	un écart est signalé et n'empêche rien. Une opération = la ligne de paiement et les lignes du même relevé que
	l'utilisateur lui rattache (prélèvement, frais). L'interface propose, le serveur écrit au brouillard seulement.
	Choix d'ergonomie : choix Sigma (aucun moteur de référence n'a de prélèvement à la source par transaction ;
	mécanisme générique de taxe : Odoo `account/models/account_tax.py:83-84`, Tryton `account/tax.py:977-984`).
-->
<script lang="ts">
	import { resolve } from '$app/paths';
	import { ErreurApi } from '#lib/api/erreurs.ts';
	import {
		lireReconnaissance,
		proposerPrelevements,
		type Controle,
		type LigneReconnue,
		type PagePropositions,
		type PropositionsPrelevement
	} from '#lib/api/prelevements.ts';
	import type { Uuid } from '#lib/api/types.ts';
	import { api } from '#lib/application.ts';
	import MessageMetier from '#lib/composants/MessageMetier.svelte';
	import { afficherDate } from '#lib/dates.ts';
	import { afficherMontant } from '#lib/editions-affichage.ts';
	import { traduire } from '#lib/i18n/index.ts';
	import {
		codesConnus,
		libelleNatureOperation,
		libelleStatutControle,
		messageIgnoreePrelevement,
		messageMotifControle,
		operationDepuisChoix,
		reconnuesAProposer,
		sansRattachement,
		type Rattachement
	} from '#lib/prelevements.ts';
	import type { Regional } from '#lib/regional.ts';
	import { libelleStatutLigne } from '#lib/tresorerie.ts';
	import '#lib/styles/editions.css';
	import { tick, untrack } from 'svelte';

	interface Props {
		cabinet: Uuid;
		dossier: Uuid;
		importId: Uuid;
		lignes: readonly LigneReconnue[];
		suivant: number | null;
		propositions: PagePropositions;
		regional: Regional;
		peutProposer: boolean;
		onmaj: () => void;
	}

	let {
		cabinet,
		dossier,
		importId,
		lignes,
		suivant,
		propositions,
		regional,
		peutProposer,
		onmaj
	}: Props = $props();

	// svelte-ignore state_referenced_locally
	let lues = $state<LigneReconnue[]>([...lignes]);
	// svelte-ignore state_referenced_locally
	let curseur = $state<number | null>(suivant);
	let paiement = $state('');

	/** Rattachement par ligne : `prelevement`, `frais` ou rien. */
	let sortes = $state<Record<string, '' | 'prelevement' | 'frais'>>({});
	let codes = $state<Record<string, string>>({});

	// La page relit la reconnaissance après une mutation (proposition de relevé, du prélèvement) : l'état copié suit
	// les nouvelles données ; un paiement ou un rattachement qui ne concerne plus une ligne à proposer disparaît.
	$effect(() => {
		lues = [...lignes];
		curseur = suivant;
		const proposables = new Set<string>(reconnuesAProposer(lignes).map((l) => l.ligne_releve));
		const toutes = new Set<string>(lignes.map((l) => l.ligne_releve));
		if (untrack(() => paiement) !== '' && !proposables.has(untrack(() => paiement))) paiement = '';
		sortes = Object.fromEntries(
			Object.entries(untrack(() => sortes)).filter(([id]) => toutes.has(id))
		);
		codes = Object.fromEntries(
			Object.entries(untrack(() => codes)).filter(([id]) => toutes.has(id))
		);
	});

	/** Choisir une ligne comme paiement retire son éventuel rattachement : une ligne n'est pas les deux à la fois. */
	function choisirPaiement(id: string): void {
		paiement = id;
		const sans = sansRattachement(sortes, codes, id);
		sortes = sans.sortes;
		codes = sans.codes;
		probleme = null;
	}
	let enCours = $state(false);
	let erreur = $state<ErreurApi | null>(null);
	let resultat = $state<PropositionsPrelevement | null>(null);
	let probleme = $state<string | null>(null);
	let zone = $state<HTMLElement>();

	const aProposer = $derived(reconnuesAProposer(lues));
	const codesProposes = $derived(codesConnus(lues));
	const rangDe = (id: string) => lues.find((l) => l.ligne_releve === id)?.ligne;
	const lienBrouillon = (id: string) =>
		resolve(`brouillard/?cabinet=${cabinet}&dossier=${dossier}&brouillon=${id}`);

	async function relire(): Promise<void> {
		let page = await lireReconnaissance(api, cabinet, dossier, importId);
		let toutes = page.lignes;
		while (page.suivant !== null && toutes.length < lues.length) {
			page = await lireReconnaissance(api, cabinet, dossier, importId, page.suivant);
			toutes = [...toutes, ...page.lignes];
		}
		lues = toutes;
		curseur = page.suivant;
	}

	async function suite(): Promise<void> {
		if (curseur === null || enCours) return;
		enCours = true;
		try {
			const p = await lireReconnaissance(api, cabinet, dossier, importId, curseur);
			const vues = new Set(lues.map((l) => l.ligne_releve));
			lues = [...lues, ...p.lignes.filter((l) => !vues.has(l.ligne_releve))];
			curseur = p.suivant;
		} catch (e) {
			if (!(e instanceof ErreurApi)) throw e;
			erreur = e;
		} finally {
			enCours = false;
		}
	}

	async function proposer(operations?: Parameters<typeof proposerPrelevements>[4]): Promise<void> {
		erreur = null;
		resultat = null;
		probleme = null;
		if (enCours) return;
		enCours = true;
		try {
			resultat = await proposerPrelevements(api, cabinet, dossier, importId, operations);
			sortes = {};
			codes = {};
			paiement = '';
			await relire();
			onmaj();
		} catch (e) {
			if (!(e instanceof ErreurApi)) throw e;
			erreur = e;
			if (e.statut === 409) await relire().catch(() => {});
		} finally {
			enCours = false;
		}
		await tick();
		zone?.focus();
	}

	function proposerOperation(): void {
		const rattachements: Rattachement[] = [];
		for (const [ligne, sorte] of Object.entries(sortes)) {
			if (sorte === 'prelevement') {
				rattachements.push({ ligne, sorte, code: codes[ligne] ?? '' });
			} else if (sorte === 'frais') {
				rattachements.push({ ligne, sorte });
			}
		}
		const r = operationDepuisChoix(paiement, rattachements);
		if (!r.ok) {
			probleme =
				'Choisissez le paiement et indiquez le code de chaque prélèvement rattaché, sans citer une ligne deux fois.';
			return;
		}
		void proposer([r.operation]);
	}

	const lectureControle = (c: Controle) =>
		c.lu === null ? '—' : `${afficherMontant(c.lu, regional)}`;
</script>

<section aria-labelledby="titre-prelevements-import">
	<h2 id="titre-prelevements-import">Prélèvements de cet import</h2>
	<p class="aide">{traduire('prelevement.controle.aide')}</p>

	<div bind:this={zone} tabindex="-1" aria-live="polite">
		{#if erreur}
			<MessageMetier {erreur} contexte="Aucune proposition n’a été faite." />
			{#if (erreur.detail?.ignorees ?? []).length > 0}
				<ul>
					{#each erreur.detail?.ignorees ?? [] as i (`${i.ligne}:${i.code}`)}
						<li>
							Ligne {typeof i.ligne === 'number' ? i.ligne : (rangDe(i.ligne) ?? '?')} : {messageIgnoreePrelevement(
								i.code
							)}
						</li>
					{/each}
				</ul>
			{/if}
		{/if}
		{#if probleme}
			<div id="prelevement-probleme" class="message message-erreur" role="alert">
				<p>{probleme}</p>
			</div>
		{/if}
		{#if resultat}
			<div class="message message-succes" role="status">
				<p>
					{resultat.propositions.length} brouillon(s) proposé(s) dans le brouillard (jamais validés).
				</p>
				<ul>
					{#each resultat.propositions as p (p.id)}
						<li>
							Paiement ligne {rangDe(p.paiement) ?? '?'} :
							{p.lignes.length} ligne(s)
							<a href={lienBrouillon(p.brouillon)}>Ouvrir le brouillon</a>
						</li>
					{/each}
					{#each resultat.ignorees as i (`${i.paiement}:${i.code}`)}
						<li>Ligne {i.ligne} ignorée : {messageIgnoreePrelevement(i.code)}</li>
					{/each}
				</ul>
			</div>
		{/if}
	</div>

	{#if peutProposer}
		<div class="barre-actions">
			<button
				type="button"
				class="bouton"
				disabled={enCours || aProposer.length === 0}
				onclick={() => proposer()}
			>
				Proposer les lignes reconnues, une par une
			</button>
		</div>
	{/if}

	{#if lues.length === 0}
		<p>Aucune ligne dans cet import.</p>
	{:else}
		<div class="defilement" role="region" aria-label="Lignes reconnues et contrôles">
			<table class="table-edition">
				<caption>
					Lignes de l’import ({regional.devise}) : reconnaissance et contrôle du calcul
				</caption>
				<thead>
					<tr>
						{#if peutProposer}<th scope="col">Paiement</th><th scope="col">Rattacher</th>{/if}
						<th scope="col">Ligne</th>
						<th scope="col">Date</th>
						<th scope="col" class="num">Montant</th>
						<th scope="col">Statut</th>
						<th scope="col">Contrôle</th>
					</tr>
				</thead>
				<tbody>
					{#each lues as l (l.ligne_releve)}
						<tr>
							{#if peutProposer}
								<td>
									{#if l.reconnue && l.statut === 'a_proposer'}
										<input
											type="radio"
											name="paiement"
											aria-label={`Choisir la ligne ${l.ligne} comme paiement`}
											value={l.ligne_releve}
											checked={paiement === l.ligne_releve}
											onchange={() => choisirPaiement(l.ligne_releve)}
										/>
									{/if}
								</td>
								<td>
									{#if l.ligne_releve !== paiement}
										<label class="sr-only" for={`rattache-${l.ligne_releve}`}>
											Rattacher la ligne {l.ligne} à l’opération
										</label>
										<select id={`rattache-${l.ligne_releve}`} bind:value={sortes[l.ligne_releve]}>
											<option value="">—</option>
											<option value="prelevement">Prélèvement</option>
											<option value="frais">Frais</option>
										</select>
										{#if sortes[l.ligne_releve] === 'prelevement'}
											<label class="sr-only" for={`code-${l.ligne_releve}`}>
												Code du prélèvement
											</label>
											<input
												id={`code-${l.ligne_releve}`}
												type="text"
												list="codes-prelevement"
												placeholder="Code"
												bind:value={codes[l.ligne_releve]}
												autocomplete="off"
											/>
										{/if}
									{/if}
								</td>
							{/if}
							<td>{l.ligne}</td>
							<td>{afficherDate(l.date, regional)}</td>
							<td class="num">{afficherMontant(l.montant, regional)}</td>
							<td>
								{libelleStatutLigne(l.statut)}{l.reconnue ? ' — reconnue' : ''}
							</td>
							<td>
								{#each l.controles as c (c.code)}
									<div>
										<span class="mono">{c.code}</span> : {libelleStatutControle(c.statut)}
										{#if c.motif}({messageMotifControle(c.motif)}){/if}
										{#if c.attendu !== null}
											attendu {afficherMontant(c.attendu, regional)}
											{#if c.attendu_avant_arrondi !== null}
												(avant arrondi {afficherMontant(c.attendu_avant_arrondi, regional)})
											{/if}
											, lu {lectureControle(c)}
											{#if c.ecart !== null}, écart {afficherMontant(c.ecart, regional)}{/if}
										{/if}
										{#if c.version_parametres !== null}
											<span class="aide">(paramètres {c.version_parametres})</span>
										{/if}
										{#if c.exoneration}
											<br />
											<span class="aide">
												Exonération {c.exoneration.code} : {c.exoneration.retenue
													? 'retenue'
													: 'non retenue'}
												{c.exoneration.motif
													? `(${messageMotifControle(c.exoneration.motif)})`
													: ''}
												{c.exoneration.fenetre_non_controlee ? traduire('prelevement.fenetre') : ''}
											</span>
										{/if}
									</div>
								{/each}
							</td>
						</tr>
					{/each}
				</tbody>
			</table>
		</div>
		<datalist id="codes-prelevement">
			{#each codesProposes as c (c)}<option value={c}></option>{/each}
		</datalist>
		{#if peutProposer}
			<button
				type="button"
				class="bouton bouton-secondaire"
				disabled={enCours || paiement === ''}
				aria-describedby={probleme ? 'prelevement-probleme' : undefined}
				onclick={proposerOperation}
			>
				Proposer l’opération (paiement et lignes rattachées)
			</button>
		{/if}
		{#if curseur !== null}
			<p>
				<button type="button" class="bouton bouton-secondaire" disabled={enCours} onclick={suite}>
					Charger la suite des lignes
				</button>
			</p>
		{/if}
	{/if}

	<h3>Propositions déjà faites</h3>
	{#if propositions.propositions.length === 0}
		<p>Aucune proposition de prélèvement pour cet import.</p>
	{:else}
		<div class="defilement" role="region" aria-label="Propositions de prélèvement">
			<table class="table-edition">
				<caption>Propositions de prélèvement ({regional.devise})</caption>
				<thead>
					<tr>
						<th scope="col">Brouillon</th>
						<th scope="col">État</th>
						<th scope="col">Lignes</th>
						<th scope="col">Contrôles</th>
					</tr>
				</thead>
				<tbody>
					{#each propositions.propositions as p (p.id)}
						<tr>
							<td><a href={lienBrouillon(p.brouillon)}>Ouvrir</a></td>
							<td>{p.etat}</td>
							<td>
								{#each p.lignes as l (l.ligne_releve)}
									<div>
										{libelleNatureOperation(l.nature)} (ligne {l.ligne}) : {afficherMontant(
											l.montant,
											regional
										)}
									</div>
								{/each}
							</td>
							<td>
								{#each p.controles as c (c.code)}
									<div>
										<span class="mono">{c.code}</span> : {libelleStatutControle(c.statut)}
										{c.motif ? `(${messageMotifControle(c.motif)})` : ''}
										{#if c.attendu !== null}attendu {afficherMontant(c.attendu, regional)},
										{/if}lu
										{afficherMontant(c.lu, regional)}
									</div>
								{/each}
							</td>
						</tr>
					{/each}
				</tbody>
			</table>
		</div>
	{/if}
</section>
